use crate::{
    api::now_ms,
    engine::{Chat, Engine, EngineError, Message},
    net::{self, Exit, NetError, Routes, Tunnel},
    relay::Relay,
    view::{Event, LiveView, Screen},
};
use muse_core::{
    alert::{Alert, Line, Watch},
    backup::SavedCookie,
    model::{Quota, Task},
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{
    webview::{cookie::time::OffsetDateTime, Cookie, NewWindowResponse},
    AppHandle, Manager, PhysicalPosition, PhysicalSize, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tokio::{
    sync::{broadcast, oneshot, OwnedSemaphorePermit, Semaphore},
    time,
};

const HOME: &str = "https://muse.ai/";
const MAX_OPEN: usize = 3;
/// Sisakan satu jendela untuk memperbarui kuota akun lain selama menyiarkan.
const MAX_VIEWS: usize = 2;
/// Setelah halaman dibuka, riwayat chat masih kosong selama beberapa detik.
const SETTLE_MS: i64 = 12_000;

/// Batas menunggu satu jawaban grup, termasuk menunggu giliran jendela.
const ASK_LIMIT: Duration = Duration::from_secs(8 * 60);
/// Muse biasanya mulai bekerja dalam beberapa detik.
const NO_REACTION: Duration = Duration::from_secs(45);

/// Muse dan penyedia login yang dipakainya.
const ALLOWED: [&str; 7] = [
    "muse.ai",
    // Perantara login resmi Muse, sesuai aturan form-action di halamannya.
    "agent.meta.ai",
    "meta.com",
    "facebook.com",
    "instagram.com",
    "accounts.google.com",
    "appleid.apple.com",
];

fn allowed(url: &Url) -> bool {
    let Some(host) = url.host_str() else { return url.as_str() == "about:blank" };
    url.scheme() == "https"
        && ALLOWED.iter().any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
}

fn label(id: &str) -> String {
    format!("acc-{id}")
}

#[derive(Default)]
struct Slot {
    opened_ms: i64,
    last_used_ms: i64,
    busy: usize,
    /// Naik setiap kali ada penonton baru.
    viewer: u64,
    screen: Option<Arc<Screen>>,
    /// Siaran yang sedang berjalan.
    viewers: usize,
    /// Terakhir dibaca lewat mode teks.
    read_ms: i64,
    /// Grup pemilik obrolan sampingan yang sedang terbuka. Kosong (`""`) berarti obrolannya belum diketahui,
    /// misalnya karena Muse memulihkan obrolan terakhir saat jendela baru dibuka.
    group: Option<String>,
    asking: bool,
    /// Pertanyaan terakhir `group`, untuk memastikan obrolannya masih yang terbuka.
    anchor: Option<Message>,
    /// Muse menunggu persetujuan selagi menjawab grup.
    approval: bool,
    /// Dipegang selama berpindah obrolan, agar dua perpindahan tidak bertabrakan.
    moving: Arc<tokio::sync::Mutex<()>>,
    watch: Watch,
    /// Ada bila VPN dipakai saat jendela dibuka, agar jalurnya bisa berganti tanpa menutup jendela.
    relay: Option<Relay>,
}

impl Slot {
    fn seen(&self) -> bool {
        self.viewers > 0 || now_ms() - self.read_ms < 6_000
    }
}

#[derive(Clone, Default)]
struct Slots(Arc<Mutex<HashMap<String, Slot>>>);

impl Slots {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Slot>> {
        self.0.lock().unwrap_or_else(|err| {
            eprintln!("Kunci daftar jendela dipulihkan setelah tugas gagal");
            self.0.clear_poison();
            err.into_inner()
        })
    }
}

/// Kunci perpindahan dibuat sekali per jendela. Akun yang dibuka ulang mendapat kunci baru.
#[derive(Clone)]
struct WindowSlot {
    slots: Slots,
    id: String,
    moving: Arc<tokio::sync::Mutex<()>>,
}

impl WindowSlot {
    fn with<R>(&self, f: impl FnOnce(&mut Slot) -> R) -> Option<R> {
        self.slots.lock().get_mut(&self.id).filter(|s| Arc::ptr_eq(&s.moving, &self.moving)).map(f)
    }

    fn mark(&self, undo: fn(&mut Slot)) -> Mark {
        Mark { window: self.clone(), undo }
    }
}

/// Mengembalikan tanda hanya pada jendela asal, juga bila tugas dibatalkan.
pub struct Mark {
    window: WindowSlot,
    undo: fn(&mut Slot),
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.window.with(self.undo);
    }
}

type Place = (PhysicalPosition<i32>, PhysicalSize<u32>);

/// Satu jendela WebView2 per akun, masing-masing dengan folder sesi sendiri.
pub struct MuseEngine {
    app: AppHandle,
    profiles: PathBuf,
    slots: Slots,
    views: Arc<Semaphore>,
    opening: tokio::sync::Mutex<()>,
    tunnel: Arc<Tunnel>,
    network: Mutex<Routing>,
    /// Letak jendela yang ditutup selagi terlihat, agar penggantinya muncul di tempat yang sama.
    places: Mutex<HashMap<String, Place>>,
}

#[derive(Default)]
struct Routing {
    /// VPN global menyala.
    on: bool,
    /// VPN khusus milik akun, yang didahulukan dari VPN global.
    own: HashMap<String, Arc<Tunnel>>,
    /// Akun yang tetap memakai internet biasa.
    direct: HashSet<String>,
}

/// Menjaga jendela tetap terbuka selama dipakai.
pub struct Lease {
    window: WindowSlot,
    win: WebviewWindow,
    settles_at_ms: i64,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.window.with(release);
    }
}

fn release(slot: &mut Slot) {
    slot.busy = slot.busy.saturating_sub(1);
    slot.last_used_ms = now_ms();
}

impl MuseEngine {
    pub fn new(app: AppHandle, profiles: PathBuf) -> Self {
        let tunnel = Arc::new(Tunnel::new(profiles.with_file_name("vpn"), "wireproxy".into()));
        Self {
            app,
            profiles,
            slots: Slots::default(),
            views: Arc::new(Semaphore::new(MAX_VIEWS)),
            opening: tokio::sync::Mutex::default(),
            tunnel,
            network: Mutex::default(),
            places: Mutex::default(),
        }
    }

    async fn lease(&self, id: &str) -> Result<Lease, EngineError> {
        // Bila semua jendela sedang dipakai, tunggu salah satunya selesai.
        for _ in 0..120 {
            if let Some(lease) = self.try_lease(id).await? {
                return Ok(lease);
            }
            time::sleep(Duration::from_millis(250)).await;
        }
        Err(EngineError::Timeout)
    }

    /// Seperti `lease`, untuk pemakaian langsung oleh pemilik.
    /// Obrolan sampingan milik grup ditinggalkan dulu, agar pesannya tidak salah tempat.
    async fn personal(&self, id: &str, start_first: bool) -> Result<Lease, EngineError> {
        let mut lease = self.lease(id).await?;
        let moving = lease.window.moving.clone();
        let _moving = moving.lock().await;
        let leave = lease.window.with(|s| !s.asking && s.group.is_some()).ok_or(EngineError::Timeout)?;
        if leave {
            ready(&lease).await?;
            self.go_home(&lease, start_first).await?;
            lease.settles_at_ms = now_ms() + SETTLE_MS;
        }
        Ok(lease)
    }

    /// Seperti `lease`, tetapi hanya bila obrolan sampingan `group` masih terbuka.
    async fn in_group(&self, id: &str, group: &str) -> Result<Lease, EngineError> {
        // Jendela baru tidak pernah berisi obrolan grup, jadi tidak perlu dibuka.
        if !self.slots.lock().contains_key(id) {
            return Err(EngineError::GroupClosed);
        }
        let lease = self.lease(id).await?;
        let moving = lease.window.moving.clone();
        let _moving = moving.lock().await;
        let (asking, open, anchor) = lease
            .window
            .with(|s| (s.asking, s.group.as_deref() == Some(group), s.anchor.clone()))
            .ok_or(EngineError::Timeout)?;
        match (asking, open) {
            (true, true) => Ok(lease),
            (true, false) => Err(EngineError::InGroup),
            (false, false) => Err(EngineError::GroupClosed),
            (false, true) => {
                ready(&lease).await?;
                let chat = read_now(&lease.win).await?;
                if anchor.is_some_and(|a| same_chat(&chat, &a)) {
                    Ok(lease)
                } else {
                    Err(EngineError::GroupClosed)
                }
            }
        }
    }

    async fn go_home(&self, lease: &Lease, start_first: bool) -> Result<(), EngineError> {
        switch_chat(&lease.win, if start_first { "open" } else { "main" }).await?;
        // Beri waktu isi obrolan lama diganti, agar pembacaan berikutnya tidak memakainya.
        time::sleep(Duration::from_secs(1)).await;
        lease
            .window
            .with(|s| {
                s.opened_ms = now_ms();
                s.group = None;
            })
            .ok_or(EngineError::Timeout)
    }

    fn asking(&self, id: &str) -> bool {
        self.slots.lock().get(id).is_some_and(|s| s.asking)
    }

    async fn try_lease(&self, id: &str) -> Result<Option<Lease>, EngineError> {
        let _opening = self.opening.lock().await;
        let mut screen = None;
        let mut relay = None;
        let vpn = match self.route(id).await {
            Ok(vpn) => vpn,
            Err(code) => {
                // Jendela yang sudah terbuka pun tidak boleh terus dipakai.
                self.close(id).await?;
                return Err(EngineError::Network(code));
            }
        };
        let win = match self.app.get_webview_window(&label(id)) {
            Some(win) => win,
            None => {
                if self.slots.lock().len() >= MAX_OPEN {
                    let Some(old) = self.idle_to_close() else { return Ok(None) };
                    self.close(&old).await?;
                }
                let failed = |e| {
                    eprintln!("gagal membuka jendela akun: {e}");
                    EngineError::Timeout
                };
                if self.has_vpn() {
                    relay = Some(Relay::start(vpn.clone()).await.map_err(|_| EngineError::Timeout)?);
                }
                let proxy = relay.as_ref().map(Relay::proxy);
                let notes = broadcast::channel(16).0;
                let mut built = self.build(id, &notes, proxy.as_deref());
                // WebView2 menolak argumen baru selama proses lama akun ini belum benar-benar berhenti.
                for _ in 0..10 {
                    if built.is_ok() {
                        break;
                    }
                    time::sleep(Duration::from_secs(1)).await;
                    built = self.build(id, &notes, proxy.as_deref());
                }
                let win = built.map_err(failed)?;
                screen = Some(Arc::new(Screen::new(&win, notes).map_err(failed)?));
                win
            }
        };
        let mut slots = self.slots.lock();
        if screen.is_some() {
            slots.insert(
                id.into(),
                Slot { opened_ms: now_ms(), group: Some(String::new()), screen, relay, ..Default::default() },
            );
        }
        let slot = slots.get_mut(id).ok_or(EngineError::Timeout)?;
        if let Some(relay) = &slot.relay {
            // Alamat VPN berubah bila wireproxy dinyalakan ulang.
            relay.switch(vpn);
        }
        slot.busy += 1;
        slot.last_used_ms = now_ms();
        let settles_at_ms = slot.opened_ms + SETTLE_MS;
        let window = WindowSlot { slots: self.slots.clone(), id: id.into(), moving: slot.moving.clone() };
        Ok(Some(Lease { window, win, settles_at_ms }))
    }

    /// Akun menganggur terlama; jendela yang sedang terlihat dipilih terakhir.
    fn idle_to_close(&self) -> Option<String> {
        let slots = self.slots.lock();
        let visible = |id: &str| {
            self.app.get_webview_window(&label(id)).is_some_and(|w| w.is_visible().unwrap_or(false))
        };
        slots
            .iter()
            .filter(|(_, s)| s.busy == 0)
            .min_by_key(|(id, s)| (visible(id), s.last_used_ms))
            .map(|(id, _)| id.clone())
    }

    /// VPN untuk akun ini, atau `None` bila memakai internet biasa.
    fn tunnel_of(&self, id: &str) -> Option<Arc<Tunnel>> {
        let network = self.network.lock().unwrap();
        if network.direct.contains(id) {
            return None;
        }
        network.own.get(id).cloned().or_else(|| network.on.then(|| self.tunnel.clone()))
    }

    fn has_vpn(&self) -> bool {
        let network = self.network.lock().unwrap();
        network.on || !network.own.is_empty()
    }

    /// Alamat proxy yang sudah dipastikan hidup. `None` berarti akun ini memakai internet biasa.
    async fn route(&self, id: &str) -> Result<Option<String>, NetError> {
        match self.tunnel_of(id) {
            Some(tunnel) => tunnel.ensure().await.map(Some),
            None => Ok(None),
        }
    }

    /// Memakai jalur baru di jendela yang sama. Jendela tanpa perantara, atau yang VPN-nya mati, ditutup.
    async fn reroute(&self, id: &str) {
        let blocked = {
            let slots = self.slots.lock();
            let relay = slots.get(id).and_then(|s| s.relay.as_ref());
            relay.map(Relay::block).is_some()
        };
        if blocked {
            if let Ok(vpn) = self.route(id).await {
                if let Some(slot) = self.slots.lock().get_mut(id) {
                    if let Some(relay) = &slot.relay {
                        relay.switch(vpn);
                    }
                    slot.opened_ms = now_ms();
                    slot.group = Some(String::new());
                    slot.anchor = None;
                }
                let win = self.app.get_webview_window(&label(id));
                if win.is_some_and(|w| w.navigate(HOME.parse().expect("URL tetap")).is_ok()) {
                    return;
                }
            }
        }
        let _ = self.close(id).await;
    }

    async fn close(&self, id: &str) -> Result<(), EngineError> {
        self.slots.lock().remove(id);
        let Some(win) = self.app.get_webview_window(&label(id)) else { return Ok(()) };
        if win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(true) {
            if let (Ok(at), Ok(size)) = (win.outer_position(), win.inner_size()) {
                self.places.lock().unwrap().insert(id.into(), (at, size));
            }
        }
        win.destroy().map_err(|_| EngineError::Timeout)?;
        for _ in 0..50 {
            if self.app.get_webview_window(&label(id)).is_none() {
                return Ok(());
            }
            time::sleep(Duration::from_millis(100)).await;
        }
        Err(EngineError::Timeout)
    }

    /// Menutup jendela hanya menyembunyikannya.
    fn build(
        &self,
        id: &str,
        notes: &broadcast::Sender<Event>,
        proxy: Option<&str>,
    ) -> tauri::Result<WebviewWindow> {
        let (links, popups) = (notes.clone(), notes.clone());
        let home = WebviewUrl::External(HOME.parse().expect("URL tetap"));
        let mut builder = WebviewWindowBuilder::new(&self.app, label(id), home)
            .title("muse-workspace: login Muse")
            .inner_size(1100.0, 820.0)
            .visible(false)
            .data_directory(self.profiles.join(id))
            .initialization_script(include_str!("scripts/background.js"))
            .on_navigation(move |url| {
                let ok = allowed(url);
                if !ok {
                    // Hanya host, karena alamat lengkapnya bisa memuat token login.
                    eprintln!("perpindahan halaman ditolak: {}", url.host_str().unwrap_or("tanpa host"));
                    let _ = links.send(Event::Link(url.to_string()));
                }
                ok
            })
            .on_new_window(move |url, _| {
                if allowed(&url) {
                    let _ = popups.send(Event::Popup);
                    NewWindowResponse::Allow
                } else {
                    let _ = popups.send(Event::Link(url.to_string()));
                    NewWindowResponse::Deny
                }
            });
        if let Some(proxy) = proxy {
            builder = builder.additional_browser_args(&net::browser_args(proxy));
        }
        let win = builder.build()?;
        if let Some((at, size)) = self.places.lock().unwrap().remove(id) {
            let _ = win.set_position(at).and_then(|()| win.set_size(size));
        }
        let handle = win.clone();
        win.on_window_event(move |event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = handle.hide();
            }
        });
        Ok(win)
    }
}

/// Skrip hanya boleh berjalan di muse.ai, bukan di halaman penyedia login.
fn on_muse(win: &WebviewWindow) -> bool {
    win.url().is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some("muse.ai"))
}

/// Di luar muse.ai bisa berarti halaman login, atau halaman galat karena jaringan mati.
fn away(win: &WebviewWindow) -> EngineError {
    match win.url() {
        Ok(url) if url.scheme() == "https" && allowed(&url) => EngineError::NeedsLogin,
        _ => EngineError::Timeout,
    }
}

/// Menjalankan skrip yang mengembalikan string JSON.
pub async fn eval(win: &WebviewWindow, js: &str) -> Result<Value, String> {
    let (tx, rx) = oneshot::channel();
    let tx = Mutex::new(Some(tx));
    win.eval_with_callback(js, move |raw| {
        if let Some(tx) = tx.lock().expect("kunci tidak pernah rusak").take() {
            let _ = tx.send(raw);
        }
    })
    .map_err(|e| e.to_string())?;
    let raw = time::timeout(Duration::from_secs(5), rx)
        .await
        .map_err(|_| "waktu skrip habis")?
        .map_err(|_| "jendela tertutup")?;
    let text: String = serde_json::from_str(&raw).map_err(|_| format!("hasil bukan string: {raw}"))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// Menunggu halaman chat siap, lalu mengembalikan isinya.
async fn ready(lease: &Lease) -> Result<Value, EngineError> {
    let win = &lease.win;
    for _ in 0..40 {
        if on_muse(win) {
            if let Ok(chat) = eval(win, &read_chat(80)).await {
                let empty = chat["messages"].as_array().is_none_or(Vec::is_empty);
                if chat["ok"] == true && !(empty && now_ms() < lease.settles_at_ms) {
                    return Ok(chat);
                }
                if chat["loggedIn"] == false {
                    return Err(EngineError::NeedsLogin);
                }
                if chat["emptyStart"] == true && now_ms() >= lease.settles_at_ms {
                    // Tanpa riwayat, pastikan sesi aktif sebelum halaman boleh disiarkan.
                    return match read_quota(win).await?["loggedIn"].as_bool() {
                        Some(true) => Ok(serde_json::json!({ "ok": true, "messages": [] })),
                        Some(false) => Err(EngineError::NeedsLogin),
                        None => Err(EngineError::PageChanged),
                    };
                }
            }
        }
        time::sleep(Duration::from_millis(500)).await;
    }
    if !on_muse(win) {
        return Err(away(win));
    }
    let check = read_quota(win).await?;
    Err(if check["loggedIn"] == false { EngineError::NeedsLogin } else { EngineError::PageChanged })
}

/// Memanggil `quota.js` sampai hasilnya siap.
async fn read_quota(win: &WebviewWindow) -> Result<Value, EngineError> {
    for _ in 0..60 {
        if on_muse(win) {
            if let Ok(value) = eval(win, include_str!("scripts/quota.js")).await {
                if value["pending"] == false {
                    return Ok(value);
                }
            }
        }
        time::sleep(Duration::from_millis(500)).await;
    }
    Err(if on_muse(win) { EngineError::Timeout } else { away(win) })
}

async fn switch_chat(win: &WebviewWindow, action: &str) -> Result<(), EngineError> {
    act(win, &include_str!("scripts/main_chat.js").replace("__ACTION__", action)).await
}

/// Menjalankan skrip aksi `{ok, error}`, diulang sebentar karena halaman butuh waktu bereaksi.
async fn act(win: &WebviewWindow, js: &str) -> Result<(), EngineError> {
    let mut last = String::new();
    let mut attempts = 25;
    // Beri panel tambahan waktu hingga 12 detik selama daftar obrolan masih dimuat.
    let mut loading = 40;
    while attempts > 0 {
        attempts -= 1;
        match eval(win, js).await {
            Ok(v) if v["ok"] == true => return Ok(()),
            Ok(v) => {
                if v["loading"] == true && loading > 0 {
                    loading -= 1;
                    attempts += 1;
                }
                last = v["error"].to_string();
            }
            Err(e) => last = e,
        }
        time::sleep(Duration::from_millis(300)).await;
    }
    eprintln!("aksi halaman Muse gagal: {last}");
    Err(EngineError::PageChanged)
}

fn read_chat(limit: usize) -> String {
    include_str!("scripts/read_chat.js").replace("__LIMIT__", &limit.to_string())
}

async fn fill(win: &WebviewWindow, text: &str, append: bool) -> Result<(), EngineError> {
    // Teks diganti terakhir, agar isinya tidak ikut dianggap penanda.
    let js = include_str!("scripts/send.js").replace("__APPEND__", &append.to_string());
    act(win, &js.replace("__TEXT__", &Value::from(text).to_string())).await
}

async fn submit(win: &WebviewWindow, text: &str) -> Result<(), EngineError> {
    fill(win, text, false).await?;
    act(win, include_str!("scripts/submit.js")).await
}

/// Membaca chat apa adanya, tanpa menunggu.
async fn read_now(win: &WebviewWindow) -> Result<Chat, EngineError> {
    if !on_muse(win) {
        return Err(EngineError::NeedsLogin);
    }
    let chat = eval(win, &read_chat(80)).await.map_err(|_| EngineError::Timeout)?;
    if chat["ok"] == true {
        Ok(to_chat(&chat))
    } else {
        Err(EngineError::PageChanged)
    }
}

/// Muse bisa mengganti ID pesan setelah pesannya sampai di server, jadi teksnya ikut diperiksa.
fn same_chat(chat: &Chat, anchor: &Message) -> bool {
    chat.messages
        .iter()
        .any(|m| (!m.id.is_empty() && m.id == anchor.id) || (m.role == anchor.role && m.text == anchor.text))
}

/// Memastikan obrolan baru sudah terbuka, agar pesan grup tidak masuk ke obrolan utama.
async fn empty_chat(win: &WebviewWindow) -> Result<(), EngineError> {
    for _ in 0..20 {
        time::sleep(Duration::from_millis(500)).await;
        if read_now(win).await.is_ok_and(|c| c.messages.is_empty()) {
            // Pesan yang dikirim terlalu cepat kadang tidak sampai ke server Muse.
            time::sleep(Duration::from_secs(2)).await;
            return Ok(());
        }
    }
    Err(EngineError::PageChanged)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawQuota {
    plan_label: String,
    plan_value: String,
    plan_used_percent: Option<u8>,
    reset_text: Option<String>,
    extra_value: Option<String>,
    extra_used_percent: Option<u8>,
}

fn to_quota(value: Value, now_ms: i64) -> Option<Quota> {
    let raw: RawQuota = serde_json::from_value(value).ok()?;
    Some(Quota {
        plan_label: raw.plan_label,
        plan_value: raw.plan_value,
        plan_used_percent: raw.plan_used_percent,
        reset_text: raw.reset_text,
        extra_value: raw.extra_value,
        extra_used_percent: raw.extra_used_percent,
        updated_at_ms: now_ms,
    })
}

fn to_chat(value: &Value) -> Chat {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let messages = value["messages"].as_array().map(Vec::as_slice).unwrap_or_default();
    Chat {
        working: value["working"] == true,
        pending_approval: value["pendingApproval"] == true,
        messages: messages
            .iter()
            .map(|m| Message { id: text(&m["id"]), role: text(&m["role"]), text: text(&m["text"]) })
            .collect(),
    }
}

impl Engine for MuseEngine {
    type View = LiveView<(Lease, OwnedSemaphorePermit, Mark)>;

    async fn view(&self, id: &str, group: Option<&str>) -> Result<Self::View, EngineError> {
        let wait = time::timeout(Duration::from_secs(5), self.views.clone().acquire_owned());
        let turn = wait.await.ok().and_then(Result::ok).ok_or(EngineError::Busy)?;
        let lease = match group {
            Some(group) => self.in_group(id, group).await?,
            None => self.personal(id, true).await?,
        };
        ready(&lease).await?;
        let (screen, viewer) = lease
            .window
            .with(|slot| {
                let screen = slot.screen.clone().ok_or(EngineError::PageChanged)?;
                slot.viewer += 1;
                slot.viewers += 1;
                Ok((screen, slot.viewer))
            })
            .ok_or(EngineError::Timeout)??;
        let window = lease.window.clone();
        let active = move || window.with(|s| s.viewer == viewer).unwrap_or(false);
        let mark = lease.window.mark(|s| s.viewers = s.viewers.saturating_sub(1));
        LiveView::start(lease.win.clone(), &screen, on_muse, Box::new(active), (lease, turn, mark))
    }

    fn approvals(&self, group: &str) -> Vec<String> {
        let slots = self.slots.lock();
        let waiting = slots.iter().filter(|(_, s)| s.approval && s.group.as_deref() == Some(group));
        waiting.map(|(id, _)| id.clone()).collect()
    }

    async fn quota(&self, id: &str) -> Result<Quota, EngineError> {
        let lease = self.lease(id).await?;
        // Tepat setelah halaman dibuka, skrip yang memuat aksi kuota bisa belum tersedia.
        for _ in 0..3 {
            let value = read_quota(&lease.win).await?;
            if value["loggedIn"] == false {
                return Err(EngineError::NeedsLogin);
            }
            if value["ok"] == true {
                return to_quota(value, now_ms()).ok_or(EngineError::PageChanged);
            }
            eprintln!("kuota belum terbaca: {}", value["error"]);
            time::sleep(Duration::from_secs(2)).await;
        }
        Err(EngineError::PageChanged)
    }

    async fn read(&self, id: &str) -> Result<Chat, EngineError> {
        let lease = self.personal(id, true).await?;
        let chat = ready(&lease).await.map(|v| to_chat(&v));
        lease.window.with(|s| s.read_ms = now_ms());
        chat
    }

    async fn send(&self, id: &str, text: &str) -> Result<(), EngineError> {
        if self.asking(id) {
            return Err(EngineError::InGroup);
        }
        let lease = self.personal(id, false).await?;
        ready(&lease).await?;
        submit(&lease.win, text).await
    }

    async fn fill(&self, id: &str, text: &str) -> Result<(), EngineError> {
        if self.asking(id) {
            return Err(EngineError::InGroup);
        }
        let lease = self.personal(id, false).await?;
        ready(&lease).await?;
        fill(&lease.win, text, true).await
    }

    async fn export(&self, id: &str) -> Result<Vec<Message>, EngineError> {
        if self.asking(id) {
            return Err(EngineError::InGroup);
        }
        let lease = self.personal(id, false).await?;
        ready(&lease).await?;
        let scroll =
            |bottom: bool| include_str!("scripts/earlier.js").replace("__BOTTOM__", &bottom.to_string());
        let read = read_chat(100_000);
        let (mut all, mut still) = (Vec::new(), 0);
        // Halaman menyimpan semua pesan yang pernah dimuat, jadi pembacaan terakhir yang terlengkap.
        // Berhenti setelah beberapa detik jumlahnya tidak bertambah.
        for _ in 0..600 {
            let page = eval(&lease.win, &read).await.map_err(|_| EngineError::Timeout)?;
            let messages = to_chat(&page).messages;
            still = if messages.len() == all.len() { still + 1 } else { 0 };
            all = messages;
            if still == 10 {
                break;
            }
            act(&lease.win, &scroll(false)).await?;
            time::sleep(Duration::from_millis(600)).await;
        }
        let _ = act(&lease.win, &scroll(true)).await;
        Ok(all)
    }

    async fn tasks(&self, id: &str) -> Result<Vec<Task>, EngineError> {
        if self.asking(id) {
            return Err(EngineError::InGroup);
        }
        let lease = self.lease(id).await?;
        ready(&lease).await?;
        let mut last = String::new();
        for _ in 0..40 {
            match eval(&lease.win, include_str!("scripts/tasks.js")).await {
                Ok(v) if v["ok"] == true => {
                    return serde_json::from_value(v["tasks"].clone()).map_err(|_| EngineError::PageChanged);
                }
                Ok(v) => last = v["error"].to_string(),
                Err(e) => last = e,
            }
            time::sleep(Duration::from_millis(500)).await;
        }
        eprintln!("tugas terjadwal tidak terbaca: {last}");
        Err(EngineError::PageChanged)
    }

    async fn ask(&self, id: &str, group: &str, text: &str, fresh: &str) -> Result<String, EngineError> {
        let end = time::Instant::now() + ASK_LIMIT;
        let lease = loop {
            // Jendela atau akunnya mungkin masih dipakai grup lain.
            if !self.asking(id) {
                if let Some(lease) = self.try_lease(id).await? {
                    break lease;
                }
            }
            if time::Instant::now() > end {
                return Err(EngineError::Timeout);
            }
            time::sleep(Duration::from_secs(1)).await;
        };
        let moving = lease.window.moving.clone();
        let moved = moving.lock().await;
        ready(&lease).await?;
        let anchor = lease
            .window
            .with(|slot| {
                slot.asking = true;
                slot.anchor.clone().filter(|_| slot.group.as_deref() == Some(group))
            })
            .ok_or(EngineError::Timeout)?;
        let _mark = lease.window.mark(|s| {
            s.asking = false;
            s.approval = false;
        });
        // Penonton bisa saja sudah berpindah obrolan, jadi catatannya dicocokkan dengan halaman.
        let known = match anchor {
            Some(anchor) => same_chat(&read_now(&lease.win).await?, &anchor),
            None => false,
        };
        if !known {
            // Belum diketahui sampai obrolan barunya benar-benar terbuka.
            lease.window.with(|s| {
                s.group = Some(String::new());
                s.anchor = None;
            });
            switch_chat(&lease.win, "new").await?;
            empty_chat(&lease.win).await?;
            lease.window.with(|s| s.group = Some(group.into())).ok_or(EngineError::Timeout)?;
        }
        let before: Vec<_> = read_now(&lease.win).await?.messages.into_iter().map(|m| m.id).collect();
        submit(&lease.win, if known { text } else { fresh }).await?;

        let mut moved = Some(moved);
        let mut asked: Option<Message> = None;
        let (mut reads, mut away) = (0, 0);
        let (mut answer, mut steady) = (String::new(), 0);
        let mut active = time::Instant::now();
        while time::Instant::now() < end {
            time::sleep(Duration::from_millis(1500)).await;
            let Ok(chat) = read_now(&lease.win).await else { continue };
            reads += 1;
            if asked.is_none() {
                asked = chat.messages.iter().find(|m| m.role == "user" && !before.contains(&m.id)).cloned();
                lease.window.with(|s| s.anchor = asked.clone().or(s.anchor.take()));
            }
            // Penonton baru boleh masuk setelah pertanyaannya dikenali.
            if asked.is_some() || reads == 10 {
                moved.take();
            }
            // Isi obrolan lain tidak boleh terbaca sebagai jawaban grup.
            if asked.as_ref().is_some_and(|a| !same_chat(&chat, a)) {
                away += 1;
                active = time::Instant::now();
                if away >= 10 && lease.window.with(|s| s.viewers) == Some(0) {
                    return Err(EngineError::Moved);
                }
                continue;
            }
            away = 0;
            lease.window.with(|s| s.approval = chat.pending_approval);
            let new: Vec<_> = chat
                .messages
                .iter()
                .filter(|m| m.role != "user" && !before.contains(&m.id))
                .map(|m| m.text.as_str())
                .collect();
            let text = new.join("\n\n");
            if chat.working || chat.pending_approval || text != answer {
                active = time::Instant::now();
            } else if text.is_empty() && active.elapsed() > NO_REACTION {
                // Misalnya saat Muse menandai pesannya "Delivery not confirmed".
                return Err(EngineError::NoReaction);
            }
            let idle = !text.is_empty() && !chat.working && !chat.pending_approval && text == answer;
            steady = if idle { steady + 1 } else { 0 };
            answer = text;
            // Muse kadang mengirim beberapa gelembung dengan jeda singkat.
            if steady == 3 {
                return Ok(answer);
            }
        }
        Err(EngineError::Timeout)
    }

    async fn set_network(&self, routes: Routes) {
        let _opening = self.opening.lock().await;
        let ids: Vec<_> = self.slots.lock().keys().cloned().collect();
        let before: Vec<_> = ids.iter().map(|id| self.tunnel_of(id)).collect();
        let mut old = std::mem::take(&mut self.network.lock().unwrap().own);
        let on = routes.global.is_some();
        // Jalur lama dimatikan di sini, jadi jendela yang memakainya tertahan sampai dapat jalur baru.
        let mut changed = Vec::new();
        if self.tunnel.set(routes.global).await {
            changed.push(self.tunnel.clone());
        }
        let mut own = HashMap::new();
        for (id, plan) in routes.own {
            let dir = || self.profiles.with_file_name("vpn");
            let tunnel =
                old.remove(&id).unwrap_or_else(|| Arc::new(Tunnel::new(dir(), format!("akun-{id}"))));
            if tunnel.set(Some(plan)).await {
                changed.push(tunnel.clone());
            }
            own.insert(id, tunnel);
        }
        for tunnel in old.into_values() {
            tunnel.set(None).await;
        }
        *self.network.lock().unwrap() = Routing { on, own, direct: routes.direct.into_iter().collect() };
        for (id, before) in ids.iter().zip(before) {
            let same = match (&before, &self.tunnel_of(id)) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b) && !changed.iter().any(|c| Arc::ptr_eq(c, b)),
                _ => false,
            };
            if !same {
                self.reroute(id).await;
            }
        }
    }

    async fn vpn_requests(&self) -> Vec<String> {
        let ids: Vec<_> = {
            let slots = self.slots.lock();
            let network = self.network.lock().unwrap();
            let has_vpn = |id: &String| network.on || network.own.contains_key(id);
            slots.keys().filter(|id| network.direct.contains(*id) && has_vpn(id)).cloned().collect()
        };
        let mut asked = Vec::new();
        for id in ids {
            let Some(win) = self.app.get_webview_window(&label(&id)) else { continue };
            if on_muse(&win)
                && eval(&win, include_str!("scripts/waitlist.js")).await.is_ok_and(|v| v["clicked"] == true)
            {
                asked.push(id);
            }
        }
        asked
    }

    async fn test_network(&self, id: Option<&str>) -> Result<Exit, EngineError> {
        let own = id.and_then(|id| self.network.lock().unwrap().own.get(id).cloned());
        own.unwrap_or_else(|| self.tunnel.clone()).test().await.map_err(EngineError::Network)
    }

    async fn install_vpn(&self) -> Result<(), EngineError> {
        self.tunnel.install().await.map_err(EngineError::Network)
    }

    async fn install_xray(&self) -> Result<(), EngineError> {
        self.tunnel.install_xray().await.map_err(EngineError::Network)
    }

    fn vpn_installed(&self) -> bool {
        self.tunnel.installed()
    }

    fn xray_installed(&self) -> bool {
        self.tunnel.xray_installed()
    }

    async fn alerts(&self) -> Vec<crate::engine::ActivityAlert> {
        let open: Vec<_> = self.slots.lock().keys().cloned().collect();
        if open.iter().any(|id| self.tunnel_of(id).is_some()) {
            // Dikunci agar jendela tidak sedang dibuka ketika diputuskan untuk ditutup.
            let _opening = self.opening.lock().await;
            for id in open {
                match self.route(&id).await {
                    Ok(vpn) => {
                        if let Some(relay) = self.slots.lock().get(&id).and_then(|s| s.relay.as_ref()) {
                            relay.switch(vpn);
                        }
                    }
                    Err(code) => {
                        eprintln!("VPN tidak siap ({code}), akun yang memakainya ditutup");
                        let _ = self.close(&id).await;
                    }
                }
            }
        }
        let ids: Vec<_> = {
            let slots = self.slots.lock();
            slots
                .iter()
                .filter(|(_, s)| now_ms() > s.opened_ms + SETTLE_MS)
                .map(|(id, _)| id.clone())
                .collect()
        };
        let mut found = Vec::new();
        for id in ids {
            let Some(win) = self.app.get_webview_window(&label(&id)) else { continue };
            let Ok(chat) = read_now(&win).await else { continue };
            let lines: Vec<_> = chat
                .messages
                .into_iter()
                .map(|m| Line { id: m.id, mine: m.role == "user", text: m.text })
                .collect();
            let mut slots = self.slots.lock();
            let Some(slot) = slots.get_mut(&id) else { continue };
            let alert = slot.watch.step(chat.working, chat.pending_approval, &lines);
            let group = slot.group.clone().filter(|id| !id.is_empty());
            match alert {
                // Jawaban grup diberitahukan sekali, saat seluruh putaran selesai.
                Some(Alert::Replied(_)) if group.is_some() => {}
                Some(event) => {
                    found.push(crate::engine::ActivityAlert { account: id, group, event, seen: slot.seen() })
                }
                _ => {}
            }
        }
        found
    }

    async fn warm_up(&self, ids: Vec<String>) {
        for id in ids.iter().take(MAX_OPEN) {
            let _ = self.lease(id).await;
        }
    }

    fn notify(&self, title: &str, body: &str, hash: &str) {
        crate::toast(title, body, hash);
    }

    async fn new_chat(&self, id: &str) -> Result<(), EngineError> {
        if self.asking(id) {
            return Err(EngineError::InGroup);
        }
        let lease = self.personal(id, false).await?;
        ready(&lease).await?;
        switch_chat(&lease.win, "new").await
    }

    async fn main_chat(&self, id: &str) -> Result<(), EngineError> {
        if self.asking(id) {
            return Err(EngineError::InGroup);
        }
        let lease = self.lease(id).await?;
        ready(&lease).await?;
        self.go_home(&lease, false).await
    }

    async fn show_login(&self, id: &str) -> Result<(), EngineError> {
        let lease = self.lease(id).await?;
        lease.win.show().and_then(|()| lease.win.set_focus()).map_err(|_| EngineError::Timeout)
    }

    async fn remove(&self, id: &str) -> Result<(), EngineError> {
        let _opening = self.opening.lock().await;
        self.close(id).await?;
        let dir = self.profiles.join(id);
        // WebView2 melepas filenya beberapa detik setelah jendela ditutup.
        for _ in 0..40 {
            if !dir.exists() || fs::remove_dir_all(&dir).is_ok() {
                return Ok(());
            }
            time::sleep(Duration::from_millis(500)).await;
        }
        Err(EngineError::Timeout)
    }

    async fn cookies(&self, id: &str) -> Result<Vec<SavedCookie>, EngineError> {
        let lease = self.lease(id).await?;
        let found = lease.win.cookies_for_url(HOME.parse().expect("URL tetap"));
        let found = found.map_err(|_| EngineError::Timeout)?;
        Ok(found
            .iter()
            .map(|c| SavedCookie {
                name: c.name().into(),
                value: c.value().into(),
                domain: c.domain().unwrap_or("muse.ai").into(),
                path: c.path().unwrap_or("/").into(),
                secure: c.secure().unwrap_or(true),
                http_only: c.http_only().unwrap_or(true),
                expires: c.expires_datetime().map(OffsetDateTime::unix_timestamp),
            })
            .collect())
    }

    async fn set_cookies(&self, id: &str, cookies: Vec<SavedCookie>) -> Result<(), EngineError> {
        let lease = self.lease(id).await?;
        for c in cookies {
            let mut cookie = Cookie::build((c.name, c.value))
                .domain(c.domain)
                .path(c.path)
                .secure(c.secure)
                .http_only(c.http_only);
            if let Some(at) = c.expires.and_then(|s| OffsetDateTime::from_unix_timestamp(s).ok()) {
                cookie = cookie.expires(at);
            }
            lease.win.set_cookie(cookie.build()).map_err(|_| EngineError::Timeout)?;
        }
        lease.win.navigate(HOME.parse().expect("URL tetap")).map_err(|_| EngineError::Timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_tasks_cannot_change_reopened_window() {
        let slots = Slots::default();
        let id = String::from("akun");
        let old = Slot { busy: 1, viewers: 1, ..Default::default() };
        let window = WindowSlot { slots: slots.clone(), id: id.clone(), moving: old.moving.clone() };
        slots.lock().insert(id.clone(), old);
        let mark = window.mark(|s| s.viewers -= 1);
        slots.lock().insert(id.clone(), Slot::default());
        drop(mark);
        assert!(window.with(release).is_none());
        assert_eq!(slots.lock()[&id].last_used_ms, 0);
    }

    #[test]
    fn slots_recover_after_panic() {
        let slots = Slots::default();
        let _ = std::panic::catch_unwind(|| {
            let _guard = slots.lock();
            panic!("uji");
        });
        assert!(slots.0.is_poisoned());
        assert!(slots.lock().is_empty());
        assert!(!slots.0.is_poisoned());
    }

    #[test]
    fn group_chat_is_recognized_by_its_question() {
        let message = |id: &str, role: &str, text: &str| Message {
            id: id.into(),
            role: role.into(),
            text: text.into(),
        };
        let chat = |messages| Chat { messages, ..Default::default() };
        let asked = message("sementara", "user", "Setuju?");
        assert!(same_chat(&chat(vec![message("server", "user", "Setuju?")]), &asked));
        assert!(same_chat(&chat(vec![message("sementara", "user", "Setuju? (diubah)")]), &asked));
        assert!(!same_chat(&chat(vec![message("lain", "assistant", "Setuju?")]), &asked));
        let blank = message("", "user", "Setuju?");
        assert!(!same_chat(&chat(vec![message("", "user", "Pribadi")]), &blank));
    }

    #[test]
    fn only_muse_and_login_hosts_are_allowed() {
        for url in [
            "https://muse.ai/",
            "https://www.facebook.com/login",
            "https://auth.meta.com/hatch/session/bootstrap/",
            "https://agent.meta.ai/oidc/start",
            "about:blank",
        ] {
            assert!(allowed(&url.parse().unwrap()), "{url}");
        }
        for url in [
            "http://muse.ai/",
            "https://evilmuse.ai/",
            "https://muse.ai.evil.example/",
            "https://example.com/?muse.ai",
            "https://www.meta.ai/",
            "file:///C:/Windows",
        ] {
            assert!(!allowed(&url.parse().unwrap()), "{url}");
        }
    }

    #[test]
    fn quota_and_chat_are_mapped() {
        let value = serde_json::json!({
            "ok": true, "loggedIn": true, "planLabel": "Free plan", "planValue": "40% used",
            "planUsedPercent": 40, "resetText": null, "extraValue": "0% used", "extraUsedPercent": 0
        });
        let quota = to_quota(value, 7).unwrap();
        assert_eq!(
            (quota.plan_used_percent, quota.extra_used_percent, quota.updated_at_ms),
            (Some(40), Some(0), 7)
        );
        assert!(to_quota(serde_json::json!({ "ok": true }), 7).is_none());

        let chat =
            to_chat(&serde_json::json!({ "working": true, "messages": [{ "role": "user", "text": "hai" }] }));
        assert!(chat.working && !chat.pending_approval);
        assert_eq!((chat.messages[0].role.as_str(), chat.messages[0].text.as_str()), ("user", "hai"));
    }
}
