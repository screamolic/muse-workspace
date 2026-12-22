use crate::{
    agents, dpapi,
    engine::{Engine, EngineError},
    groups,
    net::{self, Plan, Route, Routes, WireGuard},
    xray::Xray,
    view::{Event, View},
};
use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket},
        DefaultBodyLimit, Path, Query, Request, State, WebSocketUpgrade,
    },
    http::{header, HeaderMap, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use muse_core::{
    alert::Alert,
    auth::{self, Pairing},
    backup::{self, Backup, BackupError},
    model::{
        Account, Agent, AgentKind, Data, Device, Group, GroupMode, Network, NetworkKind, Prompt, Skill,
        TaskList,
    },
    new_id, quota, skills,
    store::{self, StoreError},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const PORT: u16 = 7878;
const LOCAL_HOSTS: [&str; 2] = ["localhost:7878", "127.0.0.1:7878"];
const COOKIE: &str = "mw";
const CSP: &str = "default-src 'self'; connect-src 'self' https://raw.githubusercontent.com/ncholis/muse-workspace/main/produk.json https://api.github.com/repos/ncholis/muse-workspace/releases/latest; img-src 'self' data:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

type Shared<E> = State<Arc<App<E>>>;
pub type Outcome<T = Json<Value>> = Result<T, Failure>;

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Kegagalan dengan kode yang dikenali tampilan web.
#[derive(Debug)]
pub struct Failure(StatusCode, pub String);

impl Failure {
    pub fn new(status: StatusCode, code: &str) -> Self {
        Self(status, code.into())
    }
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "tidak_ditemukan")
    }
    pub fn bad(code: &str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<EngineError> for Failure {
    fn from(e: EngineError) -> Self {
        match e {
            EngineError::NeedsLogin => Self::new(StatusCode::CONFLICT, "perlu_login"),
            EngineError::PageChanged => Self::new(StatusCode::BAD_GATEWAY, "halaman_berubah"),
            EngineError::Timeout => Self::new(StatusCode::GATEWAY_TIMEOUT, "waktu_habis"),
            EngineError::InGroup => Self::new(StatusCode::CONFLICT, "dipakai_grup"),
            EngineError::GroupClosed => Self::new(StatusCode::CONFLICT, "obrolan_grup_tertutup"),
            EngineError::Moved => Self::new(StatusCode::CONFLICT, "obrolan_berpindah"),
            EngineError::NoReaction => Self::new(StatusCode::GATEWAY_TIMEOUT, "tidak_dijawab"),
            EngineError::Network(code) => Self::new(StatusCode::SERVICE_UNAVAILABLE, code),
            EngineError::Busy => Self::new(StatusCode::TOO_MANY_REQUESTS, "siaran_penuh"),
        }
    }
}

impl From<StoreError> for Failure {
    fn from(e: StoreError) -> Self {
        eprintln!("{e}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "gagal_menyimpan")
    }
}

impl From<BackupError> for Failure {
    fn from(e: BackupError) -> Self {
        Self::bad(match e {
            BackupError::ShortPassphrase => "kata_sandi_pendek",
            BackupError::BadFormat => "bukan_backup",
            BackupError::WrongPassphrase => "kata_sandi_salah",
        })
    }
}

pub struct App<E> {
    pub engine: E,
    data: Mutex<Data>,
    path: PathBuf,
    pairing: Mutex<Option<Pairing>>,
    /// Nama `.ts.net` laptop ini, bila Tailscale aktif.
    remote_host: Mutex<Option<String>>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Putaran grup yang sedang berjalan.
    pub running: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    /// Dua anggota menjawab sekaligus, sehingga satu jendela tersisa untuk pemakaian lain.
    pub group_turns: tokio::sync::Semaphore,
    /// Kapan tiap grup terakhir dibuka di web.
    groups_seen: Mutex<HashMap<String, i64>>,
    unread: Mutex<HashMap<String, Unread>>,
    /// Dipegang selama pengaturan VPN diterapkan.
    applying: tokio::sync::Mutex<()>,
    /// Kondisi alert (kuota/sesi) yang sudah diberitahukan per akun, agar tidak berulang.
    alerted: Mutex<HashMap<String, String>>,
}

impl<E: Engine> App<E> {
    pub fn load(path: PathBuf, engine: E) -> Result<Arc<Self>, StoreError> {
        let mut data = store::load(&path)?;
        for group in &mut data.groups {
            groups::close_unfinished(group, "terputus");
        }
        Ok(Arc::new(Self {
            engine,
            data: Mutex::new(data),
            path,
            pairing: Mutex::default(),
            remote_host: Mutex::default(),
            locks: Mutex::default(),
            running: Mutex::default(),
            group_turns: tokio::sync::Semaphore::new(2),
            groups_seen: Mutex::default(),
            unread: Mutex::default(),
            applying: tokio::sync::Mutex::default(),
            alerted: Mutex::default(),
        }))
    }

    /// Kode baru menggantikan kode sebelumnya.
    pub fn new_code(&self) -> String {
        let pairing = Pairing::new(now_ms());
        let code = pairing.code().to_string();
        *self.pairing.lock().unwrap() = Some(pairing);
        code
    }

    pub fn has_devices(&self) -> bool {
        !self.data.lock().unwrap().devices.is_empty()
    }

    pub fn set_remote_host(&self, host: Option<String>) {
        *self.remote_host.lock().unwrap() = host;
    }

    fn notify(&self, title: &str, body: &str, hash: &str) {
        if !self.data.lock().unwrap().mute {
            self.engine.notify(title, &body.chars().take(160).collect::<String>(), hash);
        }
    }

    async fn check_alerts(&self) {
        for crate::engine::ActivityAlert { account: id, group, event, seen } in self.engine.alerts().await {
            let Ok(account) = self.account(&id) else { continue };
            let hash = group.map_or_else(|| format!("akun={id}"), |id| format!("grup={id}"));
            match event {
                Alert::Replied(text) => {
                    let mut unread = self.unread.lock().unwrap();
                    let entry = unread.entry(id).or_default();
                    entry.count = entry.count.saturating_add(1);
                    entry.revision = new_id();
                    drop(unread);
                    if !seen {
                        self.notify(&format!("{}: Muse sudah membalas", account.alias), &text, &hash);
                    }
                }
                Alert::NeedsApproval if !seen => self.notify(
                    &format!("{}: Muse menunggu persetujuan", account.alias),
                    "Buka untuk memeriksa aksinya.",
                    &hash,
                ),
                Alert::NeedsApproval => {}
            }
        }
    }

    /// Alert kuota menipis dan sesi berakhir, dievaluasi dari data tersimpan.
    /// `notify` menghormati `mute`, dan pembayaran hanya sekali per kondisi (`alerted`).
    fn check_quota_sessions(&self) {
        let (accounts, threshold, session_alert) = {
            let d = self.data.lock().unwrap();
            (d.accounts.clone(), d.quota_alert_percent, d.alert_session_expired)
        };
        for a in &accounts {
            // Sesi berakhir didahulukan: akun yang sudah logout tidak perlu alert kuota.
            let condition = match a.logged_in {
                Some(false) if session_alert => Some("sesi".to_string()),
                Some(true) if threshold > 0 => {
                    let q = a.quota.as_ref();
                    let plan = q.and_then(|q| q.plan_used_percent);
                    let extra = q.and_then(|q| q.extra_used_percent);
                    let exhausted = plan == Some(100) && extra.map_or(true, |e| e >= 100);
                    let used = match (plan, extra) {
                        (Some(100), Some(e)) => Some(e),
                        (Some(p), _) => Some(p),
                        _ => None,
                    };
                    if exhausted {
                        Some("habis".to_string())
                    } else if let Some(u) = used.filter(|u| *u >= threshold) {
                        Some(format!("kuota{u}"))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let mut alerted = self.alerted.lock().unwrap();
            match &condition {
                Some(c) if alerted.get(&a.id).is_none_or(|s| s != c) => {
                    alerted.insert(a.id.clone(), c.clone());
                    drop(alerted);
                    let hash = format!("akun={}", a.id);
                    match c.as_str() {
                        "sesi" => self.notify(
                            &format!("{}: sesi Muse berakhir", a.alias),
                            "Login lagi di laptop untuk akun ini.",
                            &hash,
                        ),
                        "habis" => self.notify(
                            &format!("{}: kuota habis", a.alias),
                            "Paket dan kuota tambahan penuh. Tunggu reset, atau pakai akun lain.",
                            &hash,
                        ),
                        _ => {
                            let used = c.strip_prefix("kuota").unwrap_or_default();
                            self.notify(
                                &format!("{}: kuota {used}% terpakai", a.alias),
                                &format!("Batas peringatan {threshold}%. Kuota bertanda persen terpakai."),
                                &hash,
                            )
                        }
                    }
                }
                None => {
                    alerted.remove(&a.id);
                }
                _ => {}
            }
        }
    }

    /// Memindahkan akun dari waiting list ke VPN. Bila VPN belum siap, akunnya dibiarkan di waiting list.
    async fn check_vpn_requests(&self) {
        for id in self.engine.vpn_requests().await {
            if let Err(e) = self.engine.test_network(Some(&id)).await {
                eprintln!("VPN belum siap untuk akun di waiting list: {e:?}");
                self.notify("VPN belum tersambung", "Buka Pengaturan, lalu Atur VPN.", &format!("akun={id}"));
                continue;
            }
            let saved = self.update(|d| {
                let a = d.accounts.iter_mut().find(|a| a.id == id).ok_or_else(Failure::not_found)?;
                a.direct = false;
                Ok(())
            });
            if saved.is_ok() {
                self.apply_network().await;
                let _ = self.engine.show_login(&id).await;
            }
        }
    }

    /// Tidak memberi tahu bila grupnya sedang dilihat.
    pub fn group_finished(&self, id: &str, name: &str, body: &str) {
        let seen = self.groups_seen.lock().unwrap().get(id).copied().unwrap_or(0);
        if now_ms() - seen > 6_000 {
            self.notify(&format!("{name} selesai menjawab"), body, &format!("grup={id}"));
        }
    }

    /// Perubahan baru berlaku setelah tersimpan ke disk.
    pub fn update<T>(&self, change: impl FnOnce(&mut Data) -> Outcome<T>) -> Outcome<T> {
        let mut data = self.data.lock().unwrap();
        let mut next = data.clone();
        let out = change(&mut next)?;
        if next != *data {
            store::save(&self.path, &next)?;
            *data = next;
        }
        Ok(out)
    }

    /// Menerapkan pengaturan VPN yang tersimpan. Pengaturan yang rusak tetap menyalakan penjagaannya,
    /// sehingga akun tidak terbuka lewat internet biasa.
    pub async fn apply_network(&self) {
        // Agar salinan pengaturan yang lebih lama tidak diterapkan belakangan.
        let _applying = self.applying.lock().await;
        let routes = {
            let d = self.data.lock().unwrap();
            let saved = |n: &Network| {
                plan(n).unwrap_or_else(|| Plan {
                    route: Route::Proxy("socks5://127.0.0.1:1".into()),
                    country: n.country.clone(),
                })
            };
            Routes {
                global: d.network.enabled.then(|| saved(&d.network)),
                own: d.account_networks.iter().map(|(id, n)| (id.clone(), saved(n))).collect(),
                direct: d.accounts.iter().filter(|a| a.direct).map(|a| a.id.clone()).collect(),
            }
        };
        self.engine.set_network(routes).await;
    }

    pub fn agent(&self, id: &str) -> Option<Agent> {
        self.data.lock().unwrap().agents.iter().find(|a| a.id == id).cloned()
    }

    /// Folder kosong tempat Claude Code dan Codex dijalankan.
    pub fn agent_dir(&self) -> PathBuf {
        self.path.with_file_name("agen")
    }

    fn skill(&self, id: Option<&str>) -> Outcome<Option<Skill>> {
        let Some(id) = id else { return Ok(None) };
        let data = self.data.lock().unwrap();
        data.skills.iter().find(|s| s.id == id).cloned().map(Some).ok_or_else(Failure::not_found)
    }

    fn account(&self, id: &str) -> Outcome<Account> {
        let data = self.data.lock().unwrap();
        data.accounts.iter().find(|a| a.id == id).cloned().ok_or_else(Failure::not_found)
    }

    /// Satu aksi chat per akun pada satu waktu.
    fn lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(id.into()).or_default().clone()
    }

    /// Mencatat status login dari hasil mesin.
    pub fn note_login<T>(&self, id: &str, result: Result<T, EngineError>) -> Outcome<T> {
        let logged_in = match &result {
            Ok(_) => Some(true),
            Err(EngineError::NeedsLogin) => Some(false),
            Err(_) => None,
        };
        if logged_in.is_some() {
            self.update(|d| {
                if let Some(a) = d.accounts.iter_mut().find(|a| a.id == id) {
                    a.logged_in = logged_in;
                }
                Ok(())
            })?;
        }
        Ok(result?)
    }
}

pub fn router<E: Engine>(app: Arc<App<E>>) -> Router {
    let api = Router::new()
        .route("/state", get(state))
        .route("/pairing", post(pairing))
        .route("/accounts", post(add_account))
        .route("/accounts/{id}", patch(edit_account).delete(remove_account))
        .route("/accounts/{id}/network", put(edit_account_network).delete(remove_account_network))
        .route("/accounts/{id}/network/test", post(test_account_network))
        .route("/accounts/{id}/login", post(login))
        .route("/accounts/{id}/refresh", post(refresh))
        .route("/accounts/{id}/new-chat", post(new_chat))
        .route("/accounts/{id}/main-chat", post(main_chat))
        .route("/accounts/{id}/chat", get(read_chat).post(send_chat))
        .route("/unread", get(unread))
        .route("/accounts/{id}/read", post(mark_read))
        .route("/accounts/{id}/continue", post(continue_chat))
        .route("/accounts/{id}/view", get(view))
        .route("/accounts/{id}/fill", post(fill_chat))
        .route("/accounts/{id}/export", post(export_chat))
        .route("/accounts/{id}/tasks", post(read_tasks))
        .route("/prompts", post(add_prompt))
        .route("/agents", post(add_agent))
        .route("/agents/{id}", put(edit_agent).delete(remove_agent))
        .route("/agents/{id}/test", post(test_agent))
        .route("/skills/scan", post(scan_skills))
        .route("/prompts/{id}", put(edit_prompt).delete(remove_prompt))
        .route("/accounts/healthcheck", post(healthcheck))
        .route("/settings", patch(edit_settings))
        .route("/network", put(edit_network))
        .route("/network/test", post(test_network))
        .route("/network/install", post(install_vpn))
        .route("/network/install-xray", post(install_xray))
        .route("/groups", post(add_group))
        .route("/groups/{id}", get(read_group).patch(edit_group).delete(remove_group))
        .route("/groups/{id}/send", post(send_group))
        .route("/groups/{id}/discuss", post(discuss_group))
        .route("/groups/{id}/stop", post(stop_group))
        .route("/skills", post(add_skill))
        .route("/skills/{id}", put(edit_skill).delete(remove_skill))
        .route("/skills/{id}/markdown", get(skill_markdown))
        .route("/devices/{id}", delete(remove_device))
        .route("/backup", post(make_backup))
        .route("/restore", post(restore).layer(DefaultBodyLimit::max(32 * 1024 * 1024)))
        .fallback(|| async { Failure::not_found() })
        .layer(middleware::from_fn_with_state(app.clone(), require_device::<E>))
        .route("/pair", post(pair));
    Router::new()
        .nest("/api", api)
        .fallback(page)
        .layer(middleware::from_fn_with_state(app.clone(), guard::<E>))
        .with_state(app)
}

#[derive(Clone, Copy)]
struct IsLocal(bool);

/// Menolak `Host` dan `Origin` asing, sehingga situs lain tidak dapat memakai API ini.
/// Hasilnya menyatakan apakah permintaan datang langsung dari laptop.
fn origin_check(request: &Request, remote_host: Option<&str>) -> Option<bool> {
    let text = |name| request.headers().get(name).and_then(|v| v.to_str().ok());
    let host = text(header::HOST)?.to_ascii_lowercase();
    let local = LOCAL_HOSTS.contains(&host.as_str());
    if !local && remote_host != Some(host.as_str()) {
        return None;
    }
    let same_origin = match text(header::ORIGIN) {
        Some(value) => value == format!("{}://{host}", if local { "http" } else { "https" }),
        // Browser selalu menyertakan Origin saat membuka WebSocket.
        None => {
            matches!(*request.method(), Method::GET | Method::HEAD)
                && !request.headers().contains_key(header::UPGRADE)
        }
    };
    // `tailscale serve` selalu menambahkan X-Forwarded-For.
    same_origin.then(|| local && !request.headers().contains_key("x-forwarded-for"))
}

async fn guard<E: Engine>(State(app): Shared<E>, mut request: Request, next: Next) -> Response {
    let remote = app.remote_host.lock().unwrap().clone();
    let Some(direct) = origin_check(&request, remote.as_deref()) else {
        return Failure::new(StatusCode::FORBIDDEN, "asal_ditolak").into_response();
    };
    request.extensions_mut().insert(IsLocal(direct));
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, CSP.parse().expect("CSP tetap"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().expect("nilai tetap"));
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().expect("nilai tetap"));
    headers.entry(header::CACHE_CONTROL).or_insert("no-store".parse().expect("nilai tetap"));
    response
}

async fn require_device<E: Engine>(State(app): Shared<E>, mut request: Request, next: Next) -> Response {
    let device =
        token(request.headers()).and_then(|t| auth::verify(&app.data.lock().unwrap().devices, t).cloned());
    let Some(device) = device else {
        return Failure::new(StatusCode::UNAUTHORIZED, "belum_terhubung").into_response();
    };
    let local = request.extensions().get::<IsLocal>().is_some_and(|l| l.0);
    // Agen menjalankan program dan memegang kunci API, dan pemindaian membaca folder laptop.
    let path = request.uri().path();
    let sensitive =
        matches!(path, "/pairing" | "/backup" | "/restore" | "/agents" | "/skills/scan" | "/network" | "/accounts/healthcheck");
    let account_vpn = path.starts_with("/accounts/") && path.contains("/network");
    if (sensitive || account_vpn || path.starts_with("/agents/") || path.starts_with("/network/")) && !local {
        return Failure::new(StatusCode::FORBIDDEN, "hanya_di_laptop").into_response();
    }
    request.extensions_mut().insert(device);
    next.run(request).await
}

fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// Teks wajib, dirapikan dan dibatasi panjangnya.
fn required(text: &str, max: usize) -> Outcome<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > max {
        return Err(Failure::bad("isian_tidak_sah"));
    }
    Ok(text.into())
}

fn done() -> Outcome {
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct PairBody {
    code: String,
    name: String,
}

async fn pair<E: Engine>(State(app): Shared<E>, Json(body): Json<PairBody>) -> Outcome<Response> {
    let name = required(&body.name, 60)?;
    let ok = app.pairing.lock().unwrap().as_mut().is_some_and(|p| p.redeem(&body.code, now_ms()));
    if !ok {
        return Err(Failure::new(StatusCode::FORBIDDEN, "kode_salah"));
    }
    let (token, device) = auth::issue(&name, now_ms());
    app.update(|d| {
        d.devices.push(device);
        Ok(())
    })?;
    let cookie = format!("{COOKIE}={token}; Path=/; Max-Age=31536000; HttpOnly; Secure; SameSite=Strict");
    Ok(([(header::SET_COOKIE, cookie)], done()?).into_response())
}

async fn state<E: Engine>(
    State(app): Shared<E>,
    device: axum::Extension<Device>,
    local: axum::Extension<IsLocal>,
) -> Json<Value> {
    let data = app.data.lock().unwrap();
    let devices: Vec<_> = data
        .devices
        .iter()
        .map(|d| json!({ "id": d.id, "name": d.name, "created_at_ms": d.created_at_ms, "current": d.id == device.id }))
        .collect();
    let groups: Vec<_> = data
        .groups
        .iter()
        .map(|g| json!({ "id": g.id, "name": g.name, "mode": g.mode, "members": g.members }))
        .collect();
    Json(json!({
        "accounts": data.accounts, "skills": data.skills, "devices": devices, "groups": groups,
        "prompts": data.prompts,
        "agents": data.agents.iter().map(public_agent).collect::<Vec<_>>(),
        "network": {
            "enabled": data.network.enabled, "kind": data.network.kind, "country": data.network.country,
            "configured": !data.network.sealed_config.is_empty(), "installed": app.engine.vpn_installed(),
            "xray_installed": app.engine.xray_installed(),
        },
        "account_networks": data.account_networks.iter()
            .map(|(id, n)| (id.clone(), json!({ "kind": n.kind, "country": n.country })))
            .collect::<serde_json::Map<_, _>>(),
        "mute": data.mute, "local": local.0.0, "version": env!("CARGO_PKG_VERSION"),
        "quota_alert_percent": data.quota_alert_percent, "alert_session_expired": data.alert_session_expired,
    }))
}

#[derive(Clone, Default, Serialize)]
struct Unread {
    count: u32,
    revision: String,
}

async fn unread<E: Engine>(State(app): Shared<E>) -> Json<HashMap<String, Unread>> {
    Json(app.unread.lock().unwrap().clone())
}

#[derive(Deserialize)]
struct MarkRead {
    revision: String,
}

async fn mark_read<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<MarkRead>,
) -> Outcome {
    let mut unread = app.unread.lock().unwrap();
    if unread.get(&id).is_some_and(|entry| entry.revision == body.revision) {
        unread.remove(&id);
    }
    done()
}

async fn pairing<E: Engine>(State(app): Shared<E>) -> Outcome {
    let host = app.remote_host.lock().unwrap().clone();
    let code = app.new_code();
    let url = host.map(|h| format!("https://{h}/#code={code}"));
    let qr = url
        .as_ref()
        .and_then(|u| qrcode::QrCode::new(u).ok())
        .map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).build());
    Ok(Json(json!({ "code": code, "url": url, "qr": qr })))
}

#[derive(Deserialize)]
struct NewAccount {
    alias: String,
    /// Dibuka tanpa VPN, misalnya selama masih di daftar tunggu Muse.
    #[serde(default)]
    direct: bool,
}

async fn add_account<E: Engine>(
    State(app): Shared<E>,
    Json(body): Json<NewAccount>,
) -> Outcome<Json<Account>> {
    let alias = required(&body.alias, 60)?;
    let account = Account { id: new_id(), alias, direct: body.direct, ..Default::default() };
    app.update(|d| {
        d.accounts.push(account.clone());
        Ok(())
    })?;
    if body.direct {
        app.apply_network().await;
    }
    Ok(Json(account))
}

#[derive(Deserialize)]
struct AccountPatch {
    alias: Option<String>,
    tags: Option<Vec<String>>,
    pinned: Option<bool>,
    direct: Option<bool>,
}

async fn edit_account<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<AccountPatch>,
) -> Outcome<Json<Account>> {
    let alias = body.alias.map(|a| required(&a, 60)).transpose()?;
    let tags = body.tags.map(|t| t.iter().map(|t| required(t, 30)).collect::<Result<_, _>>()).transpose()?;
    let account = app.update(|d| {
        let a = d.accounts.iter_mut().find(|a| a.id == id).ok_or_else(Failure::not_found)?;
        a.alias = alias.unwrap_or(std::mem::take(&mut a.alias));
        a.tags = tags.unwrap_or(std::mem::take(&mut a.tags));
        a.pinned = body.pinned.unwrap_or(a.pinned);
        a.direct = body.direct.unwrap_or(a.direct);
        Ok(Json(a.clone()))
    })?;
    if body.direct.is_some() {
        app.apply_network().await;
    }
    Ok(account)
}

async fn remove_account<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.account(&id)?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    app.engine.remove(&id).await?;
    app.update(|d| {
        d.accounts.retain(|a| a.id != id);
        d.account_networks.remove(&id);
        for group in &mut d.groups {
            group.members.retain(|m| *m != id);
        }
        Ok(())
    })?;
    app.apply_network().await;
    app.locks.lock().unwrap().remove(&id);
    app.unread.lock().unwrap().remove(&id);
    done()
}

async fn login<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.account(&id)?;
    app.engine.show_login(&id).await?;
    done()
}

async fn refresh<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome<Json<Account>> {
    app.account(&id)?;
    let fresh = app.note_login(&id, app.engine.quota(&id).await)?;
    app.update(|d| {
        let a = d.accounts.iter_mut().find(|a| a.id == id).ok_or_else(Failure::not_found)?;
        a.quota = quota::merge(a.quota.take(), Some(fresh));
        Ok(Json(a.clone()))
    })
}

async fn new_chat<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.account(&id)?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    app.note_login(&id, app.engine.new_chat(&id).await)?;
    done()
}

async fn main_chat<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.account(&id)?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    app.engine.main_chat(&id).await?;
    done()
}

async fn read_chat<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
) -> Outcome<Json<crate::engine::Chat>> {
    app.account(&id)?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    Ok(Json(app.note_login(&id, app.engine.read(&id).await)?))
}

#[derive(Deserialize)]
struct NewMessage {
    text: String,
    skill_id: Option<String>,
}

async fn send_chat<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<NewMessage>,
) -> Outcome {
    app.account(&id)?;
    let text = required(&body.text, usize::MAX)?;
    let skill = app.skill(body.skill_id.as_deref())?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    app.note_login(&id, app.engine.send(&id, &skills::compose(skill.as_ref(), &text)).await)?;
    done()
}

/// Menyiapkan draf untuk akun lain. Pengirimannya selalu oleh pemilik.
async fn continue_chat<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.account(&id)?;
    let target = quota::best(&app.data.lock().unwrap().accounts, &id).map(|a| a.id.clone());
    let target = target.ok_or_else(|| Failure::new(StatusCode::CONFLICT, "tidak_ada_akun_lain"))?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    let chat = app.note_login(&id, app.engine.read(&id).await)?;
    let messages: Vec<_> = chat.messages.into_iter().map(|m| (m.role, m.text)).collect();
    Ok(Json(json!({ "account_id": target, "draft": skills::handoff(&messages) })))
}

#[derive(Deserialize)]
struct ViewQuery {
    group: Option<String>,
}

async fn view<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Query(query): Query<ViewQuery>,
    device: axum::Extension<Device>,
    upgrade: WebSocketUpgrade,
) -> Outcome<Response> {
    app.account(&id)?;
    if let Some(group) = &query.group {
        app.update(|d| match groups::find(d, group)?.members.contains(&id) {
            true => Ok(()),
            false => Err(Failure::not_found()),
        })?;
    }
    let device = device.id.clone();
    let size = 256 * 1024;
    Ok(upgrade.max_message_size(size).on_upgrade(move |socket| stream(app, id, query.group, device, socket)))
}

/// Gambar dikirim sebagai pesan biner, sisanya JSON.
async fn stream<E: Engine>(
    app: Arc<App<E>>,
    id: String,
    group: Option<String>,
    device: String,
    mut socket: WebSocket,
) {
    let end = match app.note_login(&id, app.engine.view(&id, group.as_deref()).await) {
        Ok(mut page) => relay(&app, &device, &mut page, &mut socket).await,
        Err(failure) => failure.1,
    };
    let _ = socket.send(Message::text(json!({ "end": end }).to_string())).await;
    let _ = socket.send(Message::Close(None)).await;
    // Masukan yang belum terbaca membuat sambungan diputus paksa dan pesan di atas hilang.
    let drain = async { while let Some(Ok(_)) = socket.recv().await {} };
    let _ = tokio::time::timeout(Duration::from_secs(2), drain).await;
}

async fn relay<E: Engine>(app: &App<E>, device: &str, page: &mut E::View, socket: &mut WebSocket) -> String {
    let mut check = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(input) = serde_json::from_str(&text) {
                        page.input(input);
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return "putus".into(),
                Some(Ok(_)) => {}
            },
            event = page.next() => {
                let message = match event {
                    Event::Frame(jpeg) => Message::binary(jpeg),
                    Event::Popup => Message::text(json!({ "popup": true }).to_string()),
                    Event::Link(url) => Message::text(json!({ "link": url }).to_string()),
                    Event::Editing(on) => Message::text(json!({ "editing": on }).to_string()),
                    Event::End(reason) => return reason.into(),
                };
                let sent = tokio::time::timeout(Duration::from_secs(20), socket.send(message)).await;
                if !matches!(sent, Ok(Ok(()))) {
                    return "putus".into();
                }
            }
            // Akses yang dicabut harus langsung menghentikan siaran yang sedang berjalan.
            _ = check.tick() => {
                if !app.data.lock().unwrap().devices.iter().any(|d| d.id == device) {
                    return "belum_terhubung".into();
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct FillBody {
    text: String,
}

async fn fill_chat<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<FillBody>,
) -> Outcome {
    app.account(&id)?;
    let text = required(&body.text, usize::MAX)?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    app.note_login(&id, app.engine.fill(&id, &text).await)?;
    done()
}

async fn export_chat<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.account(&id)?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    let messages = app.note_login(&id, app.engine.export(&id).await)?;
    Ok(Json(json!({ "messages": messages })))
}

async fn read_tasks<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome<Json<Account>> {
    app.account(&id)?;
    let lock = app.lock(&id);
    let _turn = lock.lock().await;
    let items = app.note_login(&id, app.engine.tasks(&id).await)?;
    app.update(|d| {
        let a = d.accounts.iter_mut().find(|a| a.id == id).ok_or_else(Failure::not_found)?;
        a.tasks = Some(TaskList { items, updated_at_ms: now_ms() });
        Ok(Json(a.clone()))
    })
}

#[derive(Deserialize)]
struct PromptBody {
    name: String,
    text: String,
}

impl PromptBody {
    fn into_prompt(self, id: String) -> Outcome<Prompt> {
        Ok(Prompt { id, name: required(&self.name, 40)?, text: required(&self.text, usize::MAX)? })
    }
}

async fn add_prompt<E: Engine>(State(app): Shared<E>, Json(body): Json<PromptBody>) -> Outcome<Json<Prompt>> {
    let prompt = body.into_prompt(new_id())?;
    app.update(|d| {
        d.prompts.push(prompt.clone());
        Ok(())
    })?;
    Ok(Json(prompt))
}

async fn edit_prompt<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<PromptBody>,
) -> Outcome<Json<Prompt>> {
    let prompt = body.into_prompt(id)?;
    app.update(|d| {
        *d.prompts.iter_mut().find(|p| p.id == prompt.id).ok_or_else(Failure::not_found)? = prompt.clone();
        Ok(())
    })?;
    Ok(Json(prompt))
}

async fn remove_prompt<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.update(|d| {
        d.prompts.retain(|p| p.id != id);
        Ok(())
    })?;
    done()
}

#[derive(Deserialize)]
struct Settings {
    mute: bool,
    #[serde(default)]
    quota_alert_percent: Option<u8>,
    #[serde(default)]
    alert_session_expired: Option<bool>,
}

async fn edit_settings<E: Engine>(State(app): Shared<E>, Json(body): Json<Settings>) -> Outcome {
    app.update(|d| {
        d.mute = body.mute;
        if let Some(p) = body.quota_alert_percent {
            d.quota_alert_percent = p.min(100);
        }
        if let Some(s) = body.alert_session_expired {
            d.alert_session_expired = s;
        }
        Ok(())
    })?;
    app.check_quota_sessions();
    done()
}

/// Status satu akun dari healthcheck massal.
#[derive(Serialize)]
struct HealthRow {
    id: String,
    alias: String,
    status: &'static str,
    detail: String,
}

/// Memeriksa semua akun satu per satu: sesi login (lewat kuota) dan, bila VPN berlaku, exit-nya.
/// Urutan dipertahankan; kegagalan satu akun tidak menghentikan yang lain.
async fn healthcheck<E: Engine>(State(app): Shared<E>) -> Outcome<Json<Vec<HealthRow>>> {
    let ids: Vec<String> = {
        let d = app.data.lock().unwrap();
        d.accounts.iter().map(|a| a.id.clone()).collect()
    };
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        let alias = app.account(&id).map(|a| a.alias).unwrap_or_default();
        let lock = app.lock(&id);
        let _turn = lock.lock().await;
        let status;
        let detail;
        match app.note_login(&id, app.engine.quota(&id).await) {
            Ok(fresh) => {
                let _ = app.update(|d| {
                    if let Some(a) = d.accounts.iter_mut().find(|a| a.id == id) {
                        a.quota = quota::merge(a.quota.take(), Some(fresh));
                    }
                    Ok(())
                });
                let has_vpn = {
                    let d = app.data.lock().unwrap();
                    d.account_networks.contains_key(&id) || (d.network.enabled && !app.account(&id).is_ok_and(|a| a.direct))
                };
                if has_vpn {
                    match app.engine.test_network(Some(&id)).await {
                        Ok(exit) => {
                            status = "sehat";
                            detail = format!("login OK, VPN {} ({})", exit.country, exit.ip);
                        }
                        Err(e) => {
                            status = "vpn_gagal";
                            detail = format!("login OK, VPN gagal: {}", net_code(e));
                        }
                    }
                } else {
                    status = "sehat";
                    detail = "login OK, tanpa VPN".to_string();
                }
            }
            Err(f) if f.1 == "perlu_login" => {
                status = "perlu_login";
                detail = "sesi Muse berakhir, login lagi di laptop".to_string();
            }
            Err(e) => {
                status = "gagal";
                detail = format!("tidak terbaca: {}", e.1);
            }
        }
        rows.push(HealthRow { id, alias, status, detail });
    }
    app.check_quota_sessions();
    Ok(Json(rows))
}

fn net_code(e: EngineError) -> String {
    match e {
        EngineError::Network(c) => c.to_string(),
        EngineError::NeedsLogin => "perlu_login".to_string(),
        EngineError::PageChanged => "halaman_berubah".to_string(),
        EngineError::Timeout => "waktu_habis".to_string(),
        EngineError::Busy => "sibuk".to_string(),
        EngineError::InGroup => "dipakai_grup".to_string(),
        _ => "gagal".to_string(),
    }
}

fn plan(network: &Network) -> Option<Plan> {
    let config = dpapi::open(&network.sealed_config)?;
    let route = match network.kind {
        NetworkKind::Proxy => Route::Proxy(config),
        NetworkKind::WireGuard => Route::WireGuard(WireGuard::parse(&config)?),
        NetworkKind::Xray => Route::Xray(Xray::parse(&config)?),
    };
    Some(Plan { route, country: network.country.clone() })
}

#[derive(Deserialize)]
struct NetworkBody {
    /// Tidak dipakai untuk VPN khusus akun, yang menyala selama ada.
    #[serde(default)]
    enabled: bool,
    kind: NetworkKind,
    country: String,
    /// Kosong berarti yang lama dipertahankan.
    #[serde(default)]
    config: String,
}

impl NetworkBody {
    fn save_to(&self, n: &mut Network) -> Outcome<()> {
        let country = self.country.trim().to_ascii_uppercase();
        if !(country.is_empty() || (country.len() == 2 && country.chars().all(|c| c.is_ascii_alphabetic()))) {
            return Err(Failure::bad("isian_tidak_sah"));
        }
        if n.kind != self.kind {
            n.sealed_config.clear();
        }
        let config = self.config.trim();
        if !config.is_empty() {
            let (ok, code) = match self.kind {
                NetworkKind::Proxy => (net::valid_proxy(config), "proxy_tidak_sah"),
                NetworkKind::WireGuard => (WireGuard::parse(config).is_some(), "vpn_tidak_sah"),
                NetworkKind::Xray => (Xray::parse(config).is_some(), "xray_tidak_sah"),
            };
            if !ok {
                return Err(Failure::bad(code));
            }
            n.sealed_config = dpapi::seal(config).ok_or_else(|| Failure::bad("kunci_rusak"))?;
        }
        if self.enabled && n.sealed_config.is_empty() {
            return Err(Failure::bad("vpn_belum_diatur"));
        }
        (n.enabled, n.kind, n.country) = (self.enabled, self.kind, country);
        Ok(())
    }
}

async fn edit_network<E: Engine>(State(app): Shared<E>, Json(body): Json<NetworkBody>) -> Outcome {
    app.update(|d| body.save_to(&mut d.network))?;
    app.apply_network().await;
    done()
}

async fn test_network<E: Engine>(State(app): Shared<E>) -> Outcome<Json<net::Exit>> {
    Ok(Json(app.engine.test_network(None).await?))
}

/// Memberi akun VPN khusus, yang didahulukan dari VPN global.
async fn edit_account_network<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(mut body): Json<NetworkBody>,
) -> Outcome {
    body.enabled = true;
    app.update(|d| {
        let a = d.accounts.iter_mut().find(|a| a.id == id).ok_or_else(Failure::not_found)?;
        a.direct = false;
        body.save_to(d.account_networks.entry(id.clone()).or_default())
    })?;
    app.apply_network().await;
    done()
}

/// Mengembalikan akun ke VPN global.
async fn remove_account_network<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.update(|d| {
        let a = d.accounts.iter_mut().find(|a| a.id == id).ok_or_else(Failure::not_found)?;
        a.direct = false;
        d.account_networks.remove(&id);
        Ok(())
    })?;
    app.apply_network().await;
    done()
}

async fn test_account_network<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
) -> Outcome<Json<net::Exit>> {
    app.account(&id)?;
    Ok(Json(app.engine.test_network(Some(&id)).await?))
}

async fn install_vpn<E: Engine>(State(app): Shared<E>) -> Outcome {
    app.engine.install_vpn().await?;
    done()
}

async fn install_xray<E: Engine>(State(app): Shared<E>) -> Outcome {
    app.engine.install_xray().await?;
    done()
}

/// Semua yang bisa menjadi anggota grup.
fn members(d: &Data) -> Vec<String> {
    d.accounts.iter().map(|a| a.id.clone()).chain(d.agents.iter().map(|a| a.id.clone())).collect()
}

fn public_agent(a: &Agent) -> Value {
    json!({
        "id": a.id, "name": a.name, "kind": a.kind, "base_url": a.base_url, "model": a.model,
        "has_key": !a.sealed_key.is_empty(),
    })
}

#[derive(Deserialize)]
struct AgentBody {
    name: String,
    kind: AgentKind,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    model: String,
    /// Kosong berarti kunci lama dipertahankan.
    #[serde(default)]
    key: String,
}

impl AgentBody {
    fn apply(self, agent: &mut Agent) -> Outcome<()> {
        agent.name = required(&self.name, 40)?;
        agent.model = self.model.trim().into();
        // Model ikut menjadi argumen program, jadi tidak boleh menyerupai pilihan baris perintah.
        let plain = |c: char| c.is_ascii_alphanumeric() || "-_.:/@".contains(c);
        if agent.model.starts_with('-') || agent.model.len() > 100 || !agent.model.chars().all(plain) {
            return Err(Failure::bad("model_tidak_sah"));
        }
        let api = self.kind == AgentKind::Api;
        let url = if api { self.base_url.trim().to_string() } else { String::new() };
        if api && (!agents::valid_url(&url) || agent.model.is_empty()) {
            return Err(Failure::bad("alamat_api_tidak_sah"));
        }
        // Kunci lama tidak boleh ikut terkirim ke alamat yang berbeda.
        if agent.kind != self.kind || agent.base_url != url {
            agent.sealed_key.clear();
        }
        let key = self.key.trim();
        if api && !key.is_empty() {
            if !key.chars().all(|c| c.is_ascii_graphic()) {
                return Err(Failure::bad("kunci_rusak"));
            }
            agent.sealed_key = dpapi::seal(key).ok_or_else(|| Failure::bad("kunci_rusak"))?;
        }
        agent.kind = self.kind;
        agent.base_url = url;
        Ok(())
    }
}

async fn add_agent<E: Engine>(State(app): Shared<E>, Json(body): Json<AgentBody>) -> Outcome {
    let mut agent = Agent { id: new_id(), ..Default::default() };
    body.apply(&mut agent)?;
    let shown = public_agent(&agent);
    app.update(|d| {
        d.agents.push(agent);
        Ok(())
    })?;
    Ok(Json(shown))
}

async fn edit_agent<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<AgentBody>,
) -> Outcome {
    app.update(|d| {
        let agent = d.agents.iter_mut().find(|a| a.id == id).ok_or_else(Failure::not_found)?;
        body.apply(agent)?;
        Ok(Json(public_agent(agent)))
    })
}

async fn remove_agent<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.update(|d| {
        d.agents.retain(|a| a.id != id);
        for group in &mut d.groups {
            group.members.retain(|m| *m != id);
        }
        Ok(())
    })?;
    done()
}

async fn test_agent<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    let agent = app.agent(&id).ok_or_else(Failure::not_found)?;
    let reply = agents::ask(&agent, &app.agent_dir(), "Balas hanya dengan kata OK.").await;
    let reply = reply.map_err(|code| Failure::new(StatusCode::BAD_GATEWAY, &code))?;
    Ok(Json(json!({ "reply": reply.chars().take(200).collect::<String>() })))
}

#[derive(Deserialize)]
struct ScanBody {
    path: String,
}

/// Mencari `SKILL.md` di folder laptop. Hasilnya dipilih dulu oleh pemilik sebelum diimpor.
async fn scan_skills<E: Engine>(State(_): Shared<E>, Json(body): Json<ScanBody>) -> Outcome {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let root = PathBuf::from(match body.path.trim() {
        "" => format!("{home}\\.claude\\skills"),
        path => path.replacen('~', &home, usize::from(path.starts_with('~'))),
    });
    if !root.is_dir() {
        return Err(Failure::bad("folder_tidak_ada"));
    }
    let found = tokio::task::spawn_blocking(move || {
        let (mut found, mut folders) = (Vec::new(), vec![(root, 0)]);
        while let Some((folder, depth)) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() && depth < 4 && found.len() < 300 {
                    folders.push((entry.path(), depth + 1));
                } else if kind.is_file() && entry.file_name().eq_ignore_ascii_case("SKILL.md") {
                    let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
                    if let Ok(skill) = skills::parse(&text) {
                        found.push(json!({
                            "name": skill.name, "description": skill.description, "markdown": text,
                            "too_long": skill.content.chars().count() > 40_000,
                        }));
                    }
                }
            }
        }
        found.sort_by_key(|s| s["name"].as_str().unwrap_or_default().to_lowercase());
        found
    });
    let found = found.await.map_err(|_| Failure::bad("folder_tidak_ada"))?;
    Ok(Json(json!({ "skills": found })))
}

#[derive(Deserialize)]
struct GroupBody {
    name: String,
    mode: GroupMode,
    members: Vec<String>,
}

impl GroupBody {
    fn apply(self, known: &[String], group: &mut Group) -> Outcome<()> {
        group.name = required(&self.name, 60)?;
        group.mode = self.mode;
        group.members.clear();
        for id in self.members {
            if known.contains(&id) && !group.members.contains(&id) {
                group.members.push(id);
            }
        }
        if (2..=6).contains(&group.members.len()) {
            Ok(())
        } else {
            Err(Failure::bad("anggota_kurang"))
        }
    }
}

async fn add_group<E: Engine>(State(app): Shared<E>, Json(body): Json<GroupBody>) -> Outcome<Json<Group>> {
    app.update(|d| {
        let mut group = Group { id: new_id(), ..Default::default() };
        body.apply(&members(d), &mut group)?;
        d.groups.push(group.clone());
        Ok(Json(group))
    })
}

async fn edit_group<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<GroupBody>,
) -> Outcome<Json<Group>> {
    app.update(|d| {
        let known = members(d);
        let group = groups::find(d, &id)?;
        body.apply(&known, group)?;
        Ok(Json(group.clone()))
    })
}

async fn read_group<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    let group = app.update(|d| groups::find(d, &id).cloned())?;
    let running = app.running.lock().unwrap().get(&id).is_some_and(|task| !task.is_finished());
    let approvals = app.engine.approvals(&id);
    app.groups_seen.lock().unwrap().insert(id, now_ms());
    Ok(Json(json!({ "group": group, "running": running, "approvals": approvals })))
}

async fn remove_group<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    groups::stop(&app, &id)?;
    app.update(|d| {
        d.groups.retain(|g| g.id != id);
        Ok(())
    })?;
    done()
}

#[derive(Deserialize)]
struct GroupQuestion {
    text: String,
    skill_id: Option<String>,
    #[serde(default)]
    to: Vec<String>,
}

async fn send_group<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<GroupQuestion>,
) -> Outcome {
    let text = required(&body.text, usize::MAX)?;
    let skill = app.skill(body.skill_id.as_deref())?;
    groups::start(&app, &id, &text, skills::compose(skill.as_ref(), &text), body.to)?;
    done()
}

#[derive(Deserialize)]
struct Discussion {
    rounds: u8,
}

async fn discuss_group<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<Discussion>,
) -> Outcome {
    groups::discuss(&app, &id, body.rounds)?;
    done()
}

async fn stop_group<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    groups::stop(&app, &id)?;
    done()
}

/// Memantau akun yang terbuka dan memberi tahu pemilik.
pub async fn watch<E: Engine>(app: Arc<App<E>>) {
    let ids = {
        let data = app.data.lock().unwrap();
        let mut accounts: Vec<_> = data.accounts.iter().filter(|a| a.logged_in == Some(true)).collect();
        accounts.sort_by_key(|a| !a.pinned);
        if data.mute {
            Vec::new()
        } else {
            accounts.iter().map(|a| a.id.clone()).collect()
        }
    };
    app.engine.warm_up(ids).await;
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        app.check_alerts().await;
        app.check_vpn_requests().await;
        app.check_quota_sessions();
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SkillBody {
    Markdown {
        markdown: String,
    },
    Fields {
        name: String,
        #[serde(default)]
        description: String,
        content: String,
    },
}

impl SkillBody {
    fn into_skill(self, id: String) -> Outcome<Skill> {
        let skill = match self {
            Self::Markdown { markdown } => {
                skills::parse(&markdown).map_err(|_| Failure::bad("skill_tidak_sah"))?
            }
            Self::Fields { name, description, content } => {
                Skill { name, description, content, ..Default::default() }
            }
        };
        Ok(Skill {
            id,
            name: required(&skill.name, 100)?,
            description: skill.description.trim().chars().take(2000).collect(),
            content: required(&skill.content, 40_000)?,
        })
    }
}

async fn add_skill<E: Engine>(State(app): Shared<E>, Json(body): Json<SkillBody>) -> Outcome<Json<Skill>> {
    let skill = body.into_skill(new_id())?;
    app.update(|d| {
        d.skills.push(skill.clone());
        Ok(())
    })?;
    Ok(Json(skill))
}

async fn edit_skill<E: Engine>(
    State(app): Shared<E>,
    Path(id): Path<String>,
    Json(body): Json<SkillBody>,
) -> Outcome<Json<Skill>> {
    let skill = body.into_skill(id)?;
    app.update(|d| {
        *d.skills.iter_mut().find(|s| s.id == skill.id).ok_or_else(Failure::not_found)? = skill.clone();
        Ok(())
    })?;
    Ok(Json(skill))
}

async fn remove_skill<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.update(|d| {
        d.skills.retain(|s| s.id != id);
        Ok(())
    })?;
    done()
}

async fn skill_markdown<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome<Response> {
    let data = app.data.lock().unwrap();
    let skill = data.skills.iter().find(|s| s.id == id).ok_or_else(Failure::not_found)?;
    let headers = [
        (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
        (header::CONTENT_DISPOSITION, "attachment; filename=\"SKILL.md\""),
    ];
    Ok((headers, skills::to_markdown(skill)).into_response())
}

async fn remove_device<E: Engine>(State(app): Shared<E>, Path(id): Path<String>) -> Outcome {
    app.update(|d| {
        d.devices.retain(|x| x.id != id);
        Ok(())
    })?;
    done()
}

#[derive(Deserialize)]
struct BackupBody {
    passphrase: String,
}

async fn make_backup<E: Engine>(State(app): Shared<E>, Json(body): Json<BackupBody>) -> Outcome<Response> {
    if body.passphrase.chars().count() < backup::MIN_PASSPHRASE {
        return Err(BackupError::ShortPassphrase.into());
    }
    let data = app.data.lock().unwrap().clone();
    let mut cookies = BTreeMap::new();
    let mut missing = 0;
    for account in data.accounts.iter().filter(|a| a.logged_in == Some(true)) {
        match app.engine.cookies(&account.id).await {
            Ok(found) => drop(cookies.insert(account.id.clone(), found)),
            Err(_) => missing += 1,
        }
    }
    let file = Backup { accounts: data.accounts, skills: data.skills, prompts: data.prompts, cookies };
    let bytes = blocking(move || backup::seal(&file, &body.passphrase)).await?;
    let headers = [
        ("content-type", "application/octet-stream".to_string()),
        ("content-disposition", "attachment; filename=\"muse-workspace.mwb\"".into()),
        ("x-sesi-gagal", missing.to_string()),
    ];
    Ok((headers, bytes).into_response())
}

/// Argon2 berat, jadi dijalankan di luar utas server.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, BackupError> + Send + 'static,
) -> Outcome<T> {
    let out = tokio::task::spawn_blocking(work).await;
    Ok(out.map_err(|_| Failure::new(StatusCode::INTERNAL_SERVER_ERROR, "gagal_memproses"))??)
}

#[derive(Deserialize)]
struct RestoreBody {
    passphrase: String,
    file: String,
}

/// Menambahkan akun dengan ID baru; akun yang sudah ada tidak disentuh.
async fn restore<E: Engine>(State(app): Shared<E>, Json(body): Json<RestoreBody>) -> Outcome {
    let bytes = STANDARD.decode(&body.file).map_err(|_| Failure::bad("bukan_backup"))?;
    let file = blocking(move || backup::open(&bytes, &body.passphrase)).await?;
    let mut sessions = Vec::new();
    let mut accounts = file.accounts;
    for account in &mut accounts {
        let old = std::mem::replace(&mut account.id, new_id());
        account.logged_in = None;
        if let Some(cookies) = file.cookies.get(&old) {
            sessions.push((account.id.clone(), cookies.clone()));
        }
    }
    let count = accounts.len();
    app.update(|d| {
        d.accounts.extend(accounts);
        for mut skill in file.skills {
            if !d.skills.iter().any(|s| s.name == skill.name && s.content == skill.content) {
                skill.id = new_id();
                d.skills.push(skill);
            }
        }
        for mut prompt in file.prompts {
            if !d.prompts.iter().any(|p| p.name == prompt.name && p.text == prompt.text) {
                prompt.id = new_id();
                d.prompts.push(prompt);
            }
        }
        Ok(())
    })?;
    let mut restored = 0;
    for (id, cookies) in sessions {
        restored += usize::from(app.engine.set_cookies(&id, cookies).await.is_ok());
    }
    Ok(Json(json!({ "accounts": count, "sessions": restored })))
}

async fn page(request: Request) -> Response {
    let (kind, body): (_, &'static [u8]) = match request.uri().path() {
        "/" => ("text/html; charset=utf-8", include_bytes!("../../web/index.html")),
        "/app.js" => ("text/javascript; charset=utf-8", crate::assets::JS),
        "/style.css" => ("text/css; charset=utf-8", crate::assets::CSS),
        "/fonts/jakarta.woff2" => ("font/woff2", include_bytes!("../../web/fonts/jakarta.woff2")),
        "/sw.js" => ("text/javascript; charset=utf-8", include_bytes!("../../web/sw.js")),
        "/manifest.webmanifest" => {
            ("application/manifest+json", include_bytes!("../../web/manifest.webmanifest"))
        }
        "/icon-192.png" => ("image/png", include_bytes!("../../web/icon-192.png")),
        "/icon-512.png" => ("image/png", include_bytes!("../../web/icon-512.png")),
        _ => return Failure::not_found().into_response(),
    };
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-cache")], Bytes::from_static(body))
        .into_response()
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
