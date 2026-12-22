//! Jalur jaringan khusus jendela Muse. Bila jalurnya mati atau keluar dari negara yang salah, Muse tidak dibuka;
//! tidak pernah kembali diam-diam ke internet biasa.

use crate::xray::Xray;
use muse_core::sha256_hex;
use serde::Serialize;
use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
    time::{sleep, timeout},
};

/// Kode galat yang dikenal web.
pub type NetError = &'static str;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Selama itu hasil pemeriksaan negara dipercaya.
const TRUST: Duration = Duration::from_secs(45);
const TRACE: &str = "https://www.cloudflare.com/cdn-cgi/trace";
const WIREPROXY_URL: &str =
    "https://github.com/pufferffish/wireproxy/releases/download/v1.1.3/wireproxy_windows_amd64.tar.gz";
const WIREPROXY_SHA256: &str = "bce041ea9fe0f8a3351301dcbe29cdf6a523bb25cf9c62f17ebb5699a8051d0f";
const XRAY_URL: &str =
    "https://github.com/XTLS/Xray-core/releases/download/v26.11.9/Xray-windows-64.zip";
const XRAY_SHA256: &str = "1262522266337b824f07beb8e1375786b437683b3890105469088f8e17e0a69d";

#[derive(Clone, PartialEq)]
pub enum Route {
    /// Alamat proxy tanpa kata sandi, misalnya `socks5://127.0.0.1:1080`.
    Proxy(String),
    WireGuard(WireGuard),
    /// Tautan vmess:// atau vless://, dijalankan Xray sebagai SOCKS5 lokal.
    Xray(Xray),
}

#[derive(Clone, PartialEq)]
pub struct Plan {
    pub route: Route,
    /// Kode negara dua huruf; kosong berarti tidak diperiksa.
    pub country: String,
}

/// Jalur semua akun.
#[derive(Default)]
pub struct Routes {
    /// Dipakai akun yang tidak punya jalur sendiri. `None` berarti internet biasa.
    pub global: Option<Plan>,
    /// (akun, jalur khususnya)
    pub own: Vec<(String, Plan)>,
    /// Akun yang tetap memakai internet biasa.
    pub direct: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Exit {
    pub ip: String,
    pub country: String,
}

/// Isi file WireGuard yang dipakai. Baris lain diabaikan, sehingga file tidak bisa menyisipkan pengaturan.
#[derive(Debug, Clone, PartialEq)]
pub struct WireGuard {
    private_key: String,
    preshared_key: String,
    /// Baris tanpa rahasia untuk bagian Interface dan Peer.
    interface: String,
    peer: String,
    pub endpoint: String,
}

impl WireGuard {
    pub fn parse(text: &str) -> Option<Self> {
        let (mut section, mut peers) = (String::new(), 0);
        let mut out = Self {
            private_key: String::new(),
            preshared_key: String::new(),
            interface: String::new(),
            peer: String::new(),
            endpoint: String::new(),
        };
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.starts_with('[') {
                section = line.to_ascii_lowercase();
                peers += usize::from(section == "[peer]");
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            if value.is_empty()
                || !value.chars().all(|c| c.is_ascii_alphanumeric() || "+/=.:,[]- ".contains(c))
            {
                continue;
            }
            match (section.as_str(), key.as_str()) {
                ("[interface]", "privatekey") => out.private_key = value.into(),
                ("[interface]", "address" | "dns" | "mtu") => out.interface += &format!("{key} = {value}\n"),
                ("[peer]", "presharedkey") => out.preshared_key = value.into(),
                ("[peer]", "endpoint") => out.endpoint = value.into(),
                ("[peer]", "publickey" | "persistentkeepalive") => out.peer += &format!("{key} = {value}\n"),
                _ => {}
            }
        }
        let whole = peers == 1
            && out.private_key.len() == 44
            && out.interface.contains("address")
            && out.peer.contains("publickey")
            && out.endpoint.contains(':');
        whole.then_some(out)
    }

    /// Kunci privat dirujuk lewat variabel lingkungan, agar tidak tertulis di disk.
    /// wireproxy tidak mendukungnya untuk PresharedKey, yang tanpa kunci privat tidak berguna.
    fn config(&self, port: u16) -> String {
        let shared = match self.preshared_key.as_str() {
            "" => String::new(),
            key => format!("presharedkey = {key}\n"),
        };
        format!(
            "[Interface]\nprivatekey = $MW_WG_KEY\n{}\n[Peer]\n{}endpoint = {}\n{shared}\n[Socks5]\nBindAddress = 127.0.0.1:{port}\n",
            self.interface, self.peer, self.endpoint
        )
    }
}

/// `socks5://` atau `http://` dengan host dan port. WebView2 tidak bisa mengirim kata sandi proxy.
pub fn valid_proxy(url: &str) -> bool {
    let Ok(u) = tauri::Url::parse(url) else { return false };
    matches!(u.scheme(), "socks5" | "http")
        && u.host_str().is_some_and(|h| !h.is_empty())
        && u.port().is_some()
        && u.username().is_empty()
        && u.password().is_none()
        && matches!(u.path(), "" | "/")
        && u.query().is_none()
        && u.fragment().is_none()
}

/// Argumen WebView2 agar seluruh lalu lintasnya lewat proxy, termasuk pencarian nama dan WebRTC.
pub fn browser_args(proxy: &str) -> String {
    [
        // Bawaan Tauri, yang hilang bila argumen diisi sendiri.
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
        "--autoplay-policy=no-user-gesture-required",
        &format!("--proxy-server={}", proxy.trim_end_matches('/')),
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--disable-quic",
        // Nama situs hanya boleh dicari oleh proxy, bukan oleh laptop.
        "--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE 127.0.0.1\"",
    ]
    .join(" ")
}

/// Program pendamping per jenis jalur. Satu nama per jalur agar konfigurasi sementara antar-jalur tidak bertabrakan.
#[derive(Clone, Copy, PartialEq)]
enum Helper {
    WireGuard,
    Xray,
}

impl Helper {
    fn exe(self) -> &'static str {
        match self {
            Helper::WireGuard => "wireproxy.exe",
            Helper::Xray => "xray.exe",
        }
    }
}

struct Running {
    child: Child,
    proxy: String,
}

#[derive(Default)]
struct State {
    plan: Option<Plan>,
    running: Option<Running>,
    checked: Option<(Instant, Exit)>,
}

pub struct Tunnel {
    dir: PathBuf,
    /// Membedakan file milik tiap jalur; program pendampingnya dipakai bersama.
    name: String,
    state: Mutex<State>,
}

impl Tunnel {
    pub fn new(dir: PathBuf, name: String) -> Self {
        let tunnel = Self { dir, name, state: Mutex::default() };
        // Sisa dari program yang tertutup paksa. Nama berkas pid per jalur, image per helper.
        for helper in [Helper::WireGuard, Helper::Xray] {
            let pid_file = tunnel.pid_file(helper);
            if let Some(pid) = fs::read_to_string(&pid_file).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("taskkill")
                    .args(["/F", "/IM", helper.exe(), "/FI", &format!("PID eq {pid}")])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
                let _ = fs::remove_file(&pid_file);
            }
        }
        tunnel
    }

    fn pid_file(&self, helper: Helper) -> PathBuf {
        self.dir.join(format!("{}.{}", self.name, helper.exe()))
    }

    fn program(&self, helper: Helper) -> PathBuf {
        self.dir.join(helper.exe())
    }

    pub fn installed(&self) -> bool {
        self.program(Helper::WireGuard).is_file()
    }

    pub fn xray_installed(&self) -> bool {
        self.program(Helper::Xray).is_file()
    }

    /// Mengunduh versi yang sudah ditetapkan dan menolak file yang checksum-nya berbeda.
    pub async fn install(&self) -> Result<(), NetError> {
        const FAILED: NetError = "unduhan_gagal";
        fs::create_dir_all(&self.dir).map_err(|_| FAILED)?;
        let archive = self.dir.join("wireproxy.tar.gz");
        let path = archive.to_string_lossy();
        curl(&["--location", "--fail", "--proto", "=https", "--output", &path, WIREPROXY_URL], 180)
            .await
            .ok_or(FAILED)?;
        let bytes = fs::read(&archive).map_err(|_| FAILED)?;
        if sha256_hex(&bytes) != WIREPROXY_SHA256 {
            let _ = fs::remove_file(&archive);
            return Err("checksum_berbeda");
        }
        let done = Command::new(system("tar.exe"))
            .args(["-xzf", "wireproxy.tar.gz", "wireproxy.exe"])
            .current_dir(&self.dir)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .await;
        let _ = fs::remove_file(&archive);
        if done.is_ok_and(|s| s.success()) && self.installed() {
            Ok(())
        } else {
            Err(FAILED)
        }
    }

    /// Mengunduh Xray yang sudah ditetapkan dan menolak file yang checksum-nya berbeda.
    pub async fn install_xray(&self) -> Result<(), NetError> {
        // Versi dikunci; mengganti biner yang sedang berjalan bisa gagal karena berkas terkunci.
        if self.xray_installed() {
            return Ok(());
        }
        const FAILED: NetError = "unduhan_gagal";
        fs::create_dir_all(&self.dir).map_err(|_| FAILED)?;
        let archive = self.dir.join("xray.zip");
        let path = archive.to_string_lossy();
        curl(&["--location", "--fail", "--proto", "=https", "--output", &path, XRAY_URL], 180)
            .await
            .ok_or(FAILED)?;
        let bytes = fs::read(&archive).map_err(|_| FAILED)?;
        if sha256_hex(&bytes) != XRAY_SHA256 {
            let _ = fs::remove_file(&archive);
            return Err("checksum_berbeda");
        }
        let done = Command::new(system("tar.exe"))
            .args(["-xf", "xray.zip", "xray.exe"])
            .current_dir(&self.dir)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .await;
        let _ = fs::remove_file(&archive);
        if done.is_ok_and(|s| s.success()) && self.xray_installed() {
            Ok(())
        } else {
            Err(FAILED)
        }
    }

    /// Mengembalikan apakah jalurnya benar-benar berubah.
    pub async fn set(&self, plan: Option<Plan>) -> bool {
        let mut state = self.state.lock().await;
        if state.plan == plan {
            return false;
        }
        stop(&mut state, &self.dir, &self.name).await;
        state.plan = plan;
        true
    }

    /// Alamat proxy yang sudah dipastikan hidup dan keluar dari negara yang benar.
    pub async fn ensure(&self) -> Result<String, NetError> {
        self.check(false).await.map(|(proxy, _)| proxy)
    }

    pub async fn test(&self) -> Result<Exit, NetError> {
        self.check(true).await.map(|(_, exit)| exit)
    }

    async fn check(&self, again: bool) -> Result<(String, Exit), NetError> {
        let mut state = self.state.lock().await;
        let plan = state.plan.clone().ok_or("vpn_belum_diatur")?;
        let proxy = match &plan.route {
            Route::Proxy(url) => url.trim_end_matches('/').to_string(),
            Route::WireGuard(config) => {
                let alive = state.running.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
                if !alive {
                    stop(&mut state, &self.dir, &self.name).await;
                    state.running = Some(self.start(config).await?);
                }
                state.running.as_ref().map(|r| r.proxy.clone()).unwrap_or_default()
            }
            Route::Xray(config) => {
                let alive = state.running.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
                if !alive {
                    stop(&mut state, &self.dir, &self.name).await;
                    state.running = Some(self.start_xray(config).await?);
                }
                state.running.as_ref().map(|r| r.proxy.clone()).unwrap_or_default()
            }
        };
        if let Some((at, exit)) = &state.checked {
            if !again && at.elapsed() < TRUST {
                return Ok((proxy, exit.clone()));
            }
        }
        state.checked = None;
        let mut exit = None;
        // Sambungan WireGuard baru perlu beberapa detik untuk berjabat tangan.
        for _ in 0..3 {
            exit = trace(&proxy).await;
            if exit.is_some() {
                break;
            }
            sleep(Duration::from_secs(1)).await;
        }
        let exit = exit.ok_or("vpn_mati")?;
        if !plan.country.is_empty() && !exit.country.eq_ignore_ascii_case(&plan.country) {
            eprintln!("VPN keluar lewat {}, bukan {}", exit.country, plan.country);
            return Err("negara_lain");
        }
        state.checked = Some((Instant::now(), exit.clone()));
        Ok((proxy, exit))
    }

    async fn start(&self, config: &WireGuard) -> Result<Running, NetError> {
        if !self.installed() {
            return Err("wireproxy_tidak_ada");
        }
        let port = free_port()?;
        let file = self.dir.join(format!("{}.conf", self.name));
        fs::write(&file, config.config(port)).map_err(|_| "vpn_mati")?;
        let child = Command::new(self.program(Helper::WireGuard))
            .arg("-c")
            .arg(&file)
            .env("MW_WG_KEY", &config.private_key)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| "vpn_mati")?;
        self.finish(child, port, Helper::WireGuard, &file).await
    }

    async fn start_xray(&self, config: &Xray) -> Result<Running, NetError> {
        if !self.xray_installed() {
            return Err("xray_tidak_ada");
        }
        let port = free_port()?;
        let file = self.dir.join(format!("{}.json", self.name));
        fs::write(&file, config.config(port)).map_err(|_| "vpn_mati")?;
        let child = Command::new(self.program(Helper::Xray))
            .args(["run", "-c"])
            .arg(&file)
            .env("MW_UUID", config.uuid())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| "vpn_mati")?;
        self.finish(child, port, Helper::Xray, &file).await
    }

    async fn finish(&self, mut child: Child, port: u16, helper: Helper, file: &Path) -> Result<Running, NetError> {
        if let Some(pid) = child.id() {
            let _ = fs::write(self.pid_file(helper), pid.to_string());
        }
        let mut result = Err("vpn_mati");
        for _ in 0..50 {
            if !matches!(child.try_wait(), Ok(None)) {
                result = Err("vpn_tidak_sah");
                break;
            }
            if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
                result = Ok(());
                break;
            }
            sleep(Duration::from_millis(100)).await;
        }
        // Sudah dibaca program saat dimulai.
        let _ = fs::remove_file(file);
        result.map(|()| Running { child, proxy: format!("socks5://127.0.0.1:{port}") })
    }
}

fn route_helper(route: &Route) -> Helper {
    match route {
        Route::Proxy(_) | Route::WireGuard(_) => Helper::WireGuard,
        Route::Xray(_) => Helper::Xray,
    }
}

fn free_port() -> Result<u16, NetError> {
    TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|_| "vpn_mati")
}

async fn stop(state: &mut State, dir: &Path, name: &str) {
    state.checked = None;
    if let Some(mut running) = state.running.take() {
        let _ = running.child.kill().await;
        if let Some(plan) = &state.plan {
            let pid_file = dir.join(format!("{}.{}", name, route_helper(&plan.route).exe()));
            let _ = fs::remove_file(pid_file);
        }
    }
}

fn system(name: &str) -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32").join(name)
}

async fn curl(args: &[&str], seconds: u64) -> Option<String> {
    let mut command = Command::new(system("curl.exe"));
    command.args(["--silent", "--show-error", "--max-time", &seconds.to_string()]).args(args);
    // Pengaturan proxy milik pengguna tidak boleh ikut campur.
    for name in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        command.env_remove(name);
    }
    command.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).kill_on_drop(true);
    let out = timeout(Duration::from_secs(seconds + 5), command.output()).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn trace(proxy: &str) -> Option<Exit> {
    // `socks5h` membuat nama situs dicari di ujung VPN.
    let proxy = proxy.replacen("socks5://", "socks5h://", 1);
    parse_trace(&curl(&["--disable", "--noproxy", "", "--proxy", &proxy, TRACE], 7).await?)
}

fn parse_trace(text: &str) -> Option<Exit> {
    let field =
        |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')).map(str::to_string);
    Some(Exit { ip: field("ip")?, country: field("loc")? })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    fn file(extra: &str) -> String {
        format!(
            "[Interface]\r\n# kunci\r\nPrivateKey = {KEY}\r\nAddress = 10.2.0.2/32\r\nDNS = 10.2.0.1\r\n{extra}\r\n[Peer]\r\nPublicKey = {KEY}\r\nAllowedIPs = 0.0.0.0/0, ::/0\r\nEndpoint = 203.0.113.5:51820\r\n"
        )
    }

    #[test]
    fn wireguard_file_is_read_without_writing_the_key() {
        let config = WireGuard::parse(&file("")).unwrap();
        assert_eq!(config.endpoint, "203.0.113.5:51820");
        let text = config.config(4000);
        assert!(text.contains("privatekey = $MW_WG_KEY") && text.contains("BindAddress = 127.0.0.1:4000"));
        assert_eq!(text.matches(KEY).count(), 1, "hanya kunci publik yang tertulis:\n{text}");
    }

    #[test]
    fn foreign_settings_are_dropped() {
        let sneaky =
            file("PostUp = calc.exe\nDNS = $SECRET\n[Socks5]\nBindAddress = 0.0.0.0:1\nTunnelDomains = x");
        let text = WireGuard::parse(&sneaky).unwrap().config(4000);
        for word in ["calc", "SECRET", "0.0.0.0", "TunnelDomains"] {
            assert!(!text.contains(word), "{word}:\n{text}");
        }
    }

    #[test]
    fn incomplete_files_are_refused() {
        assert_eq!(WireGuard::parse("halo"), None);
        assert_eq!(WireGuard::parse(&file("").replace("Endpoint", "X")), None);
        assert_eq!(WireGuard::parse(&(file("") + "[Peer]\n")), None);
    }

    #[test]
    fn proxies_are_checked() {
        for ok in ["socks5://127.0.0.1:1080", "http://proxy.contoh:8080/"] {
            assert!(valid_proxy(ok), "{ok}");
        }
        for bad in [
            "socks5://user:pass@h:1",
            "https://h:1",
            "socks5://h",
            "h:1",
            "",
            "http://h:1/x",
            "socks5://h:1 --no-proxy-server",
        ] {
            assert!(!valid_proxy(bad), "{bad}");
        }
    }

    #[test]
    fn trace_is_read() {
        let exit = parse_trace("fl=1\nip=203.0.113.9\nts=1\nloc=US\n").unwrap();
        assert_eq!((exit.ip.as_str(), exit.country.as_str()), ("203.0.113.9", "US"));
        assert_eq!(parse_trace("<html>"), None);
    }

    #[tokio::test]
    async fn dead_proxy_is_an_error_not_a_bypass() {
        let dir = tempfile::tempdir().unwrap();
        let tunnel = Tunnel::new(dir.path().into(), "uji".into());
        assert_eq!(tunnel.ensure().await, Err("vpn_belum_diatur"));
        let plan = Plan { route: Route::Proxy("socks5://127.0.0.1:9".into()), country: "US".into() };
        tunnel.set(Some(plan)).await;
        assert_eq!(tunnel.ensure().await, Err("vpn_mati"));
        let route = Route::WireGuard(WireGuard::parse(&file("")).unwrap());
        tunnel.set(Some(Plan { route, country: "US".into() })).await;
        assert_eq!(tunnel.ensure().await, Err("wireproxy_tidak_ada"));

        let link = "vless://123e4567-e89b-12d3-a456-426614174000@127.0.0.1:443?security=none&type=tcp";
        let route = Route::Xray(Xray::parse(link).unwrap());
        tunnel.set(Some(Plan { route, country: "US".into() })).await;
        assert_eq!(tunnel.ensure().await, Err("xray_tidak_ada"));
    }
}
