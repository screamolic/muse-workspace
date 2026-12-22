use super::*;
use crate::{
    engine::{ActivityAlert, Chat, EngineError, Message},
    view::Input,
};
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use http_body_util::BodyExt;
use muse_core::{
    alert::Alert,
    backup::SavedCookie,
    model::{Quota, Task},
};
use serde_json::{json, Value};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tower::ServiceExt;

const LOCAL: &str = "localhost:7878";
const REMOTE: &str = "laptop.contoh.ts.net";

/// (proxy atau endpoint, negara)
type AppliedPlan = (String, String);
/// VPN global, akun yang dikecualikan, dan VPN khusus akun.
type AppliedNetwork = (Option<AppliedPlan>, Vec<String>, Vec<(String, AppliedPlan)>);

#[derive(Default)]
struct Fake {
    expired: AtomicBool,
    broken: AtomicBool,
    sending: AtomicBool,
    overlapped: AtomicBool,
    sent: Mutex<Vec<String>>,
    inputs: Arc<Mutex<Vec<Input>>>,
    /// (akun, pesan lanjutan, pesan bila obrolan baru)
    asked: Mutex<Vec<(String, String, String)>>,
    /// Akun yang tidak menjawab.
    silent: Mutex<Option<String>>,
    slow: AtomicBool,
    group_open: AtomicBool,
    pending: Mutex<Vec<ActivityAlert>>,
    vpn_asked: Mutex<Vec<String>>,
    vpn_ready: AtomicBool,
    shown: Mutex<Vec<String>>,
    filled: Mutex<Vec<String>>,
    network: Mutex<AppliedNetwork>,
    toasts: Mutex<Vec<(String, String, String)>>,
    cookies_set: Mutex<Vec<(String, Vec<SavedCookie>)>>,
}

impl Fake {
    fn check(&self) -> Result<(), EngineError> {
        if self.expired.load(Ordering::SeqCst) {
            return Err(EngineError::NeedsLogin);
        }
        if self.broken.load(Ordering::SeqCst) {
            return Err(EngineError::PageChanged);
        }
        Ok(())
    }
}

struct FakeView(Arc<Mutex<Vec<Input>>>, bool);

impl View for FakeView {
    async fn next(&mut self) -> Event {
        if !std::mem::replace(&mut self.1, true) {
            return Event::Frame(vec![0xff, 0xd8]);
        }
        std::future::pending().await
    }
    fn input(&self, input: Input) {
        self.0.lock().unwrap().push(input);
    }
}

impl Engine for Fake {
    type View = FakeView;

    async fn view(&self, _: &str, group: Option<&str>) -> Result<FakeView, EngineError> {
        self.check()?;
        if group.is_some() && !self.group_open.load(Ordering::SeqCst) {
            return Err(EngineError::GroupClosed);
        }
        Ok(FakeView(self.inputs.clone(), false))
    }
    fn approvals(&self, _: &str) -> Vec<String> {
        vec!["menunggu".into()]
    }
    async fn quota(&self, _: &str) -> Result<Quota, EngineError> {
        self.check()?;
        Ok(Quota { plan_used_percent: Some(40), updated_at_ms: 5, ..Default::default() })
    }
    async fn read(&self, _: &str) -> Result<Chat, EngineError> {
        self.check()?;
        let message = Message { id: "1".into(), role: "user".into(), text: "resep soto".into() };
        Ok(Chat { messages: vec![message], ..Default::default() })
    }
    async fn send(&self, _: &str, text: &str) -> Result<(), EngineError> {
        self.check()?;
        if self.sending.swap(true, Ordering::SeqCst) {
            self.overlapped.store(true, Ordering::SeqCst);
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.sending.store(false, Ordering::SeqCst);
        self.sent.lock().unwrap().push(text.into());
        Ok(())
    }
    async fn ask(&self, id: &str, _: &str, text: &str, fresh: &str) -> Result<String, EngineError> {
        self.asked.lock().unwrap().push((id.into(), text.into(), fresh.into()));
        if self.slow.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.silent.lock().unwrap().as_deref() == Some(id) {
            return Err(EngineError::NeedsLogin);
        }
        Ok(format!("jawaban ke-{}", self.asked.lock().unwrap().len()))
    }
    async fn set_network(&self, routes: net::Routes) {
        let show = |p: Plan| match p.route {
            Route::Proxy(url) => (url, p.country),
            Route::WireGuard(w) => (w.endpoint, p.country),
            Route::Xray(x) => (x.uuid().to_string(), p.country),
        };
        let own = routes.own.into_iter().map(|(id, p)| (id, show(p))).collect();
        *self.network.lock().unwrap() = (routes.global.map(show), routes.direct, own);
    }
    async fn vpn_requests(&self) -> Vec<String> {
        std::mem::take(&mut self.vpn_asked.lock().unwrap())
    }
    async fn test_network(&self, _: Option<&str>) -> Result<net::Exit, EngineError> {
        if self.vpn_ready.load(Ordering::SeqCst) {
            return Ok(net::Exit { ip: "203.0.113.5".into(), country: "US".into() });
        }
        Err(EngineError::Network("negara_lain"))
    }
    async fn install_vpn(&self) -> Result<(), EngineError> {
        Ok(())
    }
    async fn install_xray(&self) -> Result<(), EngineError> {
        Ok(())
    }
    fn vpn_installed(&self) -> bool {
        true
    }
    fn xray_installed(&self) -> bool {
        true
    }
    async fn fill(&self, _: &str, text: &str) -> Result<(), EngineError> {
        self.check()?;
        self.filled.lock().unwrap().push(text.into());
        Ok(())
    }
    async fn export(&self, id: &str) -> Result<Vec<Message>, EngineError> {
        Ok(self.read(id).await?.messages)
    }
    async fn tasks(&self, _: &str) -> Result<Vec<Task>, EngineError> {
        self.check()?;
        Ok(vec![Task { title: "Cek laporan".into(), repeat: "Daily".into(), ..Default::default() }])
    }
    async fn alerts(&self) -> Vec<ActivityAlert> {
        std::mem::take(&mut self.pending.lock().unwrap())
    }
    async fn warm_up(&self, _: Vec<String>) {}
    fn notify(&self, title: &str, body: &str, hash: &str) {
        self.toasts.lock().unwrap().push((title.into(), body.into(), hash.into()));
    }
    async fn new_chat(&self, _: &str) -> Result<(), EngineError> {
        self.check()
    }
    async fn main_chat(&self, _: &str) -> Result<(), EngineError> {
        Ok(())
    }
    async fn show_login(&self, id: &str) -> Result<(), EngineError> {
        self.shown.lock().unwrap().push(id.into());
        Ok(())
    }
    async fn remove(&self, _: &str) -> Result<(), EngineError> {
        self.check()
    }
    async fn cookies(&self, _: &str) -> Result<Vec<SavedCookie>, EngineError> {
        Ok(vec![SavedCookie { name: "sid".into(), value: "rahasia-muse".into(), ..Default::default() }])
    }
    async fn set_cookies(&self, id: &str, cookies: Vec<SavedCookie>) -> Result<(), EngineError> {
        self.cookies_set.lock().unwrap().push((id.into(), cookies));
        Ok(())
    }
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    bytes: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into()
    }
}

struct Client {
    app: Arc<App<Fake>>,
    cookie: String,
    _dir: tempfile::TempDir,
}

impl Client {
    async fn unpaired() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = App::load(dir.path().join("data.json"), Fake::default()).unwrap();
        app.set_remote_host(Some(REMOTE.into()));
        Self { app, cookie: String::new(), _dir: dir }
    }

    async fn new() -> Self {
        let mut client = Self::unpaired().await;
        let code = client.app.new_code();
        let reply = client.post("/api/pair", json!({ "code": code, "name": "Uji" })).await;
        assert_eq!(reply.status, StatusCode::OK);
        let cookie = reply.headers[header::SET_COOKIE].to_str().unwrap();
        client.cookie = cookie.split(';').next().unwrap().into();
        client
    }

    async fn raw(&self, request: Request<Body>) -> Reply {
        let response = router(self.app.clone()).oneshot(request).await.unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        Reply { status, headers, bytes: response.into_body().collect().await.unwrap().to_bytes().into() }
    }

    fn request(&self, method: &str, path: &str, host: &str, body: Option<Value>) -> Request<Body> {
        let scheme = if host == REMOTE { "https" } else { "http" };
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, host)
            .header(header::ORIGIN, format!("{scheme}://{host}"))
            .header(header::COOKIE, &self.cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap()
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.raw(self.request(method, path, LOCAL, body)).await
    }
    async fn get(&self, path: &str) -> Reply {
        self.call("GET", path, None).await
    }
    async fn post(&self, path: &str, body: Value) -> Reply {
        self.call("POST", path, Some(body)).await
    }
    async fn add(&self, alias: &str) -> String {
        let reply = self.post("/api/accounts", json!({ "alias": alias })).await;
        reply.json()["id"].as_str().expect("akun dibuat").into()
    }
}

#[tokio::test]
async fn api_needs_device() {
    let c = Client::unpaired().await;
    for (method, path) in [
        ("GET", "/api/state"),
        ("POST", "/api/accounts"),
        ("GET", "/api/accounts/x/chat"),
        ("POST", "/api/pairing"),
        ("POST", "/api/backup"),
    ] {
        assert_eq!(c.call(method, path, None).await.status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn wrong_code_is_rejected() {
    let c = Client::unpaired().await;
    assert_eq!(c.post("/api/pair", json!({ "code": "AAAAAAAA", "name": "x" })).await.status, 403);
    c.app.new_code();
    assert_eq!(c.post("/api/pair", json!({ "code": "SALAH", "name": "x" })).await.status, 403);
}

#[tokio::test]
async fn foreign_host_is_rejected() {
    let c = Client::new().await;
    let reply = c.raw(c.request("GET", "/api/state", "evil.example", None)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(c.raw(c.request("GET", "/api/state", REMOTE, None)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn foreign_origin_is_rejected() {
    let c = Client::new().await;
    for origin in [Some("https://evil.example"), Some("http://localhost:3000"), None] {
        let mut request = c.request("POST", "/api/accounts", LOCAL, Some(json!({ "alias": "x" })));
        request.headers_mut().remove(header::ORIGIN);
        if let Some(origin) = origin {
            request.headers_mut().insert(header::ORIGIN, origin.parse().unwrap());
        }
        assert_eq!(c.raw(request).await.status, StatusCode::FORBIDDEN, "{origin:?}");
    }
}

#[tokio::test]
async fn pair_cookie_is_safe() {
    let c = Client::unpaired().await;
    let code = c.app.new_code();
    let reply = c.post("/api/pair", json!({ "code": code, "name": "HP" })).await;
    let cookie = reply.headers[header::SET_COOKIE].to_str().unwrap();
    for part in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/"] {
        assert!(cookie.contains(part), "{cookie}");
    }
}

#[tokio::test]
async fn expired_session_is_409_and_marks_account() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    c.post(&format!("/api/accounts/{id}/refresh"), json!({})).await;
    c.app.engine.expired.store(true, Ordering::SeqCst);
    let reply = c.post(&format!("/api/accounts/{id}/chat"), json!({ "text": "halo" })).await;
    assert_eq!((reply.status, &reply.json()["error"]), (StatusCode::CONFLICT, &json!("perlu_login")));
    let account = &c.get("/api/state").await.json()["accounts"][0];
    assert_eq!(account["logged_in"], false);
    assert_eq!(account["quota"]["plan_used_percent"], 40);
}

#[tokio::test]
async fn failed_refresh_keeps_quota() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    assert_eq!(c.post(&format!("/api/accounts/{id}/refresh"), json!({})).await.status, 200);
    c.app.engine.broken.store(true, Ordering::SeqCst);
    let reply = c.post(&format!("/api/accounts/{id}/refresh"), json!({})).await;
    assert_eq!((reply.status, &reply.json()["error"]), (StatusCode::BAD_GATEWAY, &json!("halaman_berubah")));
    let account = &c.get("/api/state").await.json()["accounts"][0];
    assert_eq!((&account["logged_in"], &account["quota"]["plan_used_percent"]), (&json!(true), &json!(40)));
}

#[tokio::test]
async fn sends_are_serialized() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    let path = format!("/api/accounts/{id}/chat");
    let (a, b) =
        tokio::join!(c.post(&path, json!({ "text": "satu" })), c.post(&path, json!({ "text": "dua" })));
    assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK));
    assert_eq!(c.app.engine.sent.lock().unwrap().len(), 2);
    assert!(!c.app.engine.overlapped.load(Ordering::SeqCst));
}

#[tokio::test]
async fn skill_is_put_before_message() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    let markdown = "---\nname: ringkas\ndescription: pendek\n---\nJawab singkat.";
    let skill = c.post("/api/skills", json!({ "markdown": markdown })).await.json();
    let body = json!({ "text": "Halo", "skill_id": skill["id"] });
    assert_eq!(c.post(&format!("/api/accounts/{id}/chat"), body).await.status, 200);
    assert_eq!(c.app.engine.sent.lock().unwrap()[0], "Jawab singkat.\n\n---\n\nHalo");
    let gone = json!({ "text": "Halo", "skill_id": "tidak-ada" });
    assert_eq!(c.post(&format!("/api/accounts/{id}/chat"), gone).await.status, 404);
}

#[tokio::test]
async fn continue_never_submits() {
    let c = Client::new().await;
    let (from, to) = (c.add("Kerja").await, c.add("Riset").await);
    let path = format!("/api/accounts/{from}/continue");
    assert_eq!(c.post(&path, json!({})).await.status, 409, "belum ada akun lain yang login");
    c.post(&format!("/api/accounts/{to}/refresh"), json!({})).await;
    let reply = c.post(&path, json!({})).await.json();
    assert_eq!(reply["account_id"], json!(to));
    assert!(reply["draft"].as_str().unwrap().contains("resep soto"));
    assert!(c.app.engine.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn state_has_no_secrets() {
    let c = Client::new().await;
    let text = c.get("/api/state").await.text();
    assert!(text.contains("\"Uji\"") && !text.contains("token"), "{text}");
}

#[tokio::test]
async fn accounts_persist_and_validate() {
    let c = Client::new().await;
    assert_eq!(c.post("/api/accounts", json!({ "alias": "  " })).await.status, 400);
    let id = c.add(" Kerja ").await;
    let body = json!({ "pinned": true, "tags": ["a"] });
    assert_eq!(c.call("PATCH", &format!("/api/accounts/{id}"), Some(body)).await.status, 200);
    let saved = store::load(&c.app.path).unwrap();
    assert_eq!((saved.accounts[0].alias.as_str(), saved.accounts[0].pinned), ("Kerja", true));
    assert_eq!(c.call("DELETE", &format!("/api/accounts/{id}"), None).await.status, 200);
    assert!(store::load(&c.app.path).unwrap().accounts.is_empty());
    assert_eq!(c.get(&format!("/api/accounts/{id}/chat")).await.status, 404);
}

#[tokio::test]
async fn failed_session_removal_keeps_account() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    c.app.engine.broken.store(true, Ordering::SeqCst);
    assert_eq!(c.call("DELETE", &format!("/api/accounts/{id}"), None).await.status, 502);
    assert_eq!(c.get("/api/state").await.json()["accounts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn revoked_device_is_locked_out() {
    let c = Client::new().await;
    let id = c.get("/api/state").await.json()["devices"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(c.call("DELETE", &format!("/api/devices/{id}"), None).await.status, 200);
    assert_eq!(c.get("/api/state").await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn pairing_and_backup_are_local_only() {
    let c = Client::new().await;
    for path in [
        "/api/pairing",
        "/api/backup",
        "/api/restore",
        "/api/agents",
        "/api/agents/x/test",
        "/api/network/test",
        "/api/network/install",
        "/api/skills/scan",
        "/api/accounts/x/network",
        "/api/accounts/x/network/test",
    ] {
        let body = json!({ "passphrase": "kata sandi panjang", "file": "" });
        let remote = c.request("POST", path, REMOTE, Some(body.clone()));
        assert_eq!(c.raw(remote).await.status, StatusCode::FORBIDDEN, "{path}");
        // Permintaan dari Tailscale yang mengaku sebagai localhost.
        let mut spoofed = c.request("POST", path, LOCAL, Some(body));
        spoofed.headers_mut().insert("x-forwarded-for", "100.64.0.2".parse().unwrap());
        assert_eq!(c.raw(spoofed).await.status, StatusCode::FORBIDDEN, "{path}");
    }
    let reply = c.post("/api/pairing", json!({})).await.json();
    assert_eq!(reply["code"].as_str().unwrap().len(), 8);
    assert_eq!(reply["url"], format!("https://{REMOTE}/#code={}", reply["code"].as_str().unwrap()));
    assert!(reply["qr"].as_str().unwrap().contains("<svg"));
}

#[tokio::test]
async fn backup_round_trip_adds_accounts() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    c.post(&format!("/api/accounts/{id}/refresh"), json!({})).await;
    assert_eq!(c.post("/api/backup", json!({ "passphrase": "pendek" })).await.status, 400);
    let file = c.post("/api/backup", json!({ "passphrase": "kata sandi panjang" })).await;
    assert_eq!(file.status, 200);
    assert!(!file.text().contains("rahasia-muse"));
    let file = STANDARD.encode(&file.bytes);

    let before = c.get("/api/state").await.text();
    let wrong = json!({ "passphrase": "kata sandi keliru", "file": file });
    assert_eq!(c.post("/api/restore", wrong).await.status, 400);
    assert_eq!(c.get("/api/state").await.text(), before);

    let right = json!({ "passphrase": "kata sandi panjang", "file": file });
    let reply = c.post("/api/restore", right).await;
    assert_eq!((reply.status, reply.json()), (StatusCode::OK, json!({ "accounts": 1, "sessions": 1 })));
    let accounts = c.get("/api/state").await.json()["accounts"].clone();
    assert_eq!(accounts.as_array().unwrap().len(), 2);
    let set = c.app.engine.cookies_set.lock().unwrap();
    assert_eq!((json!(set[0].0), set[0].1[0].value.as_str()), (accounts[1]["id"].clone(), "rahasia-muse"));
    assert_ne!(accounts[1]["id"], json!(id));
}

#[tokio::test]
async fn static_files_have_csp() {
    let c = Client::unpaired().await;
    let page = c.get("/").await;
    assert_eq!(page.status, StatusCode::OK);
    let csp = page.headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(csp.contains("default-src 'self'") && csp.contains("frame-ancestors 'none'"), "{csp}");
    let manifest = c.get("/manifest.webmanifest").await;
    assert_eq!(manifest.headers[header::CONTENT_TYPE], "application/manifest+json");
    for (path, kind) in [
        ("/app.js", "text/javascript; charset=utf-8"),
        ("/style.css", "text/css; charset=utf-8"),
        ("/fonts/jakarta.woff2", "font/woff2"),
    ] {
        let asset = c.get(path).await;
        assert_eq!(asset.status, StatusCode::OK, "{path}");
        assert_eq!(asset.headers[header::CONTENT_TYPE], kind);
    }
    assert_eq!(c.get("/api/tidak-ada").await.status, StatusCode::UNAUTHORIZED);
}

/// Server sungguhan, karena `oneshot` tidak mendukung WebSocket.
async fn open_view(
    c: &Client,
    path: &str,
    origin: Option<&str>,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::Error,
> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = router(c.app.clone());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let mut request = format!("ws://{address}/api/accounts/{path}").into_client_request().unwrap();
    request.headers_mut().insert(header::HOST, LOCAL.parse().unwrap());
    request.headers_mut().insert(header::COOKIE, c.cookie.parse().unwrap());
    if let Some(origin) = origin {
        request.headers_mut().insert(header::ORIGIN, origin.parse().unwrap());
    }
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}

#[tokio::test]
async fn view_needs_same_origin() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    assert!(open_view(&c, &format!("{id}/view"), None).await.is_err());
    assert!(open_view(&c, &format!("{id}/view"), Some("https://evil.example")).await.is_err());
    assert!(open_view(&c, "tidak-ada/view", Some("http://localhost:7878")).await.is_err());
    let mut stranger = Client::unpaired().await;
    stranger.app = c.app.clone();
    assert!(open_view(&stranger, &format!("{id}/view"), Some("http://localhost:7878")).await.is_err());
}

#[tokio::test]
async fn view_streams_and_stops_when_device_is_revoked() {
    use futures_util::{SinkExt, StreamExt};
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    let mut ws = open_view(&c, &format!("{id}/view"), Some("http://localhost:7878")).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap().into_data().as_ref(), [0xff, 0xd8]);
    ws.send(r#"{"t":"text","text":"hai"}"#.into()).await.unwrap();
    ws.send(r#"{"method":"Runtime.evaluate"}"#.into()).await.unwrap();

    while c.app.engine.inputs.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let device = c.get("/api/state").await.json()["devices"][0]["id"].as_str().unwrap().to_string();
    c.call("DELETE", &format!("/api/devices/{device}"), None).await;
    let end = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(end.into_text().unwrap().as_str(), r#"{"end":"belum_terhubung"}"#);
    assert_eq!(*c.app.engine.inputs.lock().unwrap(), [Input::Text { text: "hai".into() }]);
}

#[tokio::test]
async fn view_reports_expired_session() {
    use futures_util::StreamExt;
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    c.app.engine.expired.store(true, Ordering::SeqCst);
    let mut ws = open_view(&c, &format!("{id}/view"), Some("http://localhost:7878")).await.unwrap();
    let end = ws.next().await.unwrap().unwrap();
    assert_eq!(end.into_text().unwrap().as_str(), r#"{"end":"perlu_login"}"#);
}

#[tokio::test]
async fn view_can_show_the_group_chat() {
    use futures_util::StreamExt;
    let c = Client::new().await;
    let (id, ids) = group(&c, "parallel").await;
    let outsider = c.add("Lain").await;
    let origin = Some("http://localhost:7878");
    assert!(open_view(&c, &format!("{outsider}/view?group={id}"), origin).await.is_err());
    assert!(open_view(&c, &format!("{}/view?group=tidak-ada", ids[0]), origin).await.is_err());

    let path = format!("{}/view?group={id}", ids[0]);
    let mut ws = open_view(&c, &path, origin).await.unwrap();
    let end = ws.next().await.unwrap().unwrap();
    assert_eq!(end.into_text().unwrap().as_str(), r#"{"end":"obrolan_grup_tertutup"}"#);
    c.app.engine.group_open.store(true, Ordering::SeqCst);
    let mut ws = open_view(&c, &path, origin).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap().into_data().as_ref(), [0xff, 0xd8]);
    assert_eq!(c.get(&format!("/api/groups/{id}")).await.json()["approvals"], json!(["menunggu"]));
}

async fn group(c: &Client, mode: &str) -> (String, [String; 2]) {
    let ids = [c.add("Kerja").await, c.add("Riset").await];
    let reply = c.post("/api/groups", json!({ "name": "Tim", "mode": mode, "members": ids })).await;
    (reply.json()["id"].as_str().expect("grup dibuat").into(), ids)
}

/// Menunggu putaran selesai, lalu mengembalikan pesannya.
async fn settled(c: &Client, id: &str) -> Vec<Value> {
    for _ in 0..2000 {
        if c.app.running.lock().unwrap().get(id).is_none_or(|t| t.is_finished()) {
            let data = c.app.data.lock().unwrap();
            let group = data.groups.iter().find(|g| g.id == id).unwrap();
            return group.messages.iter().map(|m| json!(m)).collect();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("putaran tidak selesai");
}

#[tokio::test]
async fn group_parallel_asks_everyone_the_same() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "parallel").await;
    assert_eq!(c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?" })).await.status, 200);
    let messages = settled(&c, &id).await;
    assert_eq!(messages.len(), 3);
    assert!(messages.iter().all(|m| m["status"] == "done"));
    let asked = c.app.engine.asked.lock().unwrap().clone();
    assert!(ids.iter().all(|i| asked.iter().any(|a| a.0 == *i && a.1 == "Halo?" && a.2.ends_with("Halo?"))));
    let toast = c.app.engine.toasts.lock().unwrap()[0].clone();
    assert_eq!((toast.0.as_str(), toast.2), ("Tim selesai menjawab", format!("grup={id}")));
}

#[tokio::test]
async fn group_second_round_carries_what_others_said() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "parallel").await;
    for text in ["Satu?", "Dua?", "Tiga?"] {
        c.post(&format!("/api/groups/{id}/send"), json!({ "text": text })).await;
        settled(&c, &id).await;
    }
    let asked = c.app.engine.asked.lock().unwrap().clone();
    let mine: Vec<_> = asked.iter().filter(|a| a.0 == ids[0]).collect();
    let (second, third) = (mine[1], mine[2]);
    assert!(second.1.contains("### Riset\n> jawaban ke-") && second.1.ends_with("Dua?"));
    assert!(!second.1.contains("### Kerja") && !second.1.contains("Satu?"));
    assert!(second.2.contains("### Pemilik\n> Satu?") && second.2.contains("### Kerja"));
    // Yang sudah diterima tidak dikirim lagi.
    assert_eq!(third.1.matches("### Riset").count(), 1);
}

#[tokio::test]
async fn group_resends_what_a_failed_member_missed() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "parallel").await;
    let send = format!("/api/groups/{id}/send");
    *c.app.engine.silent.lock().unwrap() = Some(ids[1].clone());
    c.post(&send, json!({ "text": "Satu?" })).await;
    settled(&c, &id).await;
    *c.app.engine.silent.lock().unwrap() = None;
    c.post(&send, json!({ "text": "Dua?" })).await;
    settled(&c, &id).await;
    let asked = c.app.engine.asked.lock().unwrap().clone();
    let last = asked.iter().rfind(|a| a.0 == ids[1]).unwrap();
    assert!(last.1.contains("### Pemilik\n> Satu?") && last.1.contains("### Kerja\n> jawaban ke-"));
}

#[tokio::test]
async fn group_asks_only_the_chosen_member() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "review").await;
    let send = format!("/api/groups/{id}/send");
    let wrong = c.post(&send, json!({ "text": "Halo?", "to": [ids[0], "tidak-ada"] })).await;
    assert_eq!((wrong.status, &wrong.json()["error"]), (StatusCode::BAD_REQUEST, &json!("bukan_anggota")));
    assert!(settled(&c, &id).await.is_empty());

    c.post(&send, json!({ "text": "Satu?", "to": [ids[1]] })).await;
    let messages = settled(&c, &id).await;
    // Satu jawaban tidak perlu disimpulkan.
    assert_eq!((messages.len(), &messages[0]["to"]), (2, &json!([ids[1]])));
    assert!(c.app.engine.asked.lock().unwrap().iter().all(|a| a.0 == ids[1]));

    c.post(&send, json!({ "text": "Dua?" })).await;
    settled(&c, &id).await;
    let asked = c.app.engine.asked.lock().unwrap().clone();
    let other = asked.iter().find(|a| a.0 == ids[0]).unwrap();
    assert!(other.1.contains("### Pemilik (untuk Riset)\n> Satu?") && other.1.contains("> jawaban ke-1"));
}

#[tokio::test]
async fn group_relay_is_in_order_and_passes_answers() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "relay").await;
    c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?" })).await;
    settled(&c, &id).await;
    let asked = c.app.engine.asked.lock().unwrap().clone();
    assert_eq!((asked[0].0.as_str(), asked[1].0.as_str()), (ids[0].as_str(), ids[1].as_str()));
    assert!(!asked[0].1.contains("jawaban ke-") && asked[1].1.contains("### Kerja\n> jawaban ke-1"));
}

#[tokio::test]
async fn group_review_ends_with_first_member() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "review").await;
    c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?" })).await;
    let messages = settled(&c, &id).await;
    assert_eq!(
        (messages.len(), &messages[3]["summary"], &messages[3]["status"]),
        (4, &json!(true), &json!("done"))
    );
    let last = c.app.engine.asked.lock().unwrap()[2].clone();
    assert!(last.0 == ids[0] && !last.1.contains("### Kerja") && last.1.contains("### Riset"));
}

#[tokio::test]
async fn group_discussion_takes_turns_and_ends() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "review").await;
    let discuss = format!("/api/groups/{id}/discuss");
    assert_eq!(c.post(&discuss, json!({ "rounds": 1 })).await.json()["error"], "belum_ada_jawaban");
    c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?", "to": [ids[0]] })).await;
    settled(&c, &id).await;
    for rounds in [0, 4] {
        assert_eq!(c.post(&discuss, json!({ "rounds": rounds })).await.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(c.post(&discuss, json!({ "rounds": 2 })).await.status, 200);
    let messages = settled(&c, &id).await;
    assert_eq!((messages.len(), &messages[5]["status"]), (6, &json!("done")));
    let asked = c.app.engine.asked.lock().unwrap().clone();
    let order: Vec<_> = asked[1..].iter().map(|a| a.0.as_str()).collect();
    assert_eq!(order, [&ids[0], &ids[1], &ids[0], &ids[1]]);
    // Yang tidak ditanya tadi menerima pertanyaannya, lalu tanggapan terbaru dari putaran yang sama.
    assert!(asked[2].1.starts_with("Halo?") && asked[2].1.contains("> jawaban ke-2"));
    assert!(asked[3].1.contains("> jawaban ke-3") && !asked[3].1.contains("Halo?"));
}

#[tokio::test]
async fn group_discussion_stops_when_only_one_member_answers() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "parallel").await;
    *c.app.engine.silent.lock().unwrap() = Some(ids[1].clone());
    c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?" })).await;
    settled(&c, &id).await;
    c.post(&format!("/api/groups/{id}/discuss"), json!({ "rounds": 3 })).await;
    assert_eq!(settled(&c, &id).await.len(), 5);
}

#[tokio::test]
async fn group_survives_a_failing_member() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "review").await;
    *c.app.engine.silent.lock().unwrap() = Some(ids[1].clone());
    c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?" })).await;
    let messages = settled(&c, &id).await;
    assert_eq!((&messages[1]["status"], &messages[2]["error"]), (&json!("done"), &json!("perlu_login")));
    assert_eq!(messages[3]["error"], "kurang_jawaban");
    assert_eq!(c.get("/api/state").await.json()["accounts"][1]["logged_in"], false);
}

#[tokio::test]
async fn group_runs_once_and_can_be_stopped() {
    let c = Client::new().await;
    let (id, _) = group(&c, "parallel").await;
    c.app.engine.slow.store(true, Ordering::SeqCst);
    let send = format!("/api/groups/{id}/send");
    assert_eq!(c.post(&send, json!({ "text": "Halo?" })).await.status, 200);
    let again = c.post(&send, json!({ "text": "Lagi?" })).await;
    assert_eq!((again.status, &again.json()["error"]), (StatusCode::CONFLICT, &json!("grup_masih_menjawab")));
    assert_eq!(c.post(&format!("/api/groups/{id}/stop"), json!({})).await.status, 200);
    let reply = c.get(&format!("/api/groups/{id}")).await.json();
    assert_eq!(
        (&reply["running"], &reply["group"]["messages"][1]["error"]),
        (&json!(false), &json!("dihentikan"))
    );
    // Setelah dihentikan, grup bisa dipakai lagi.
    c.app.engine.slow.store(false, Ordering::SeqCst);
    assert_eq!(c.post(&send, json!({ "text": "Lagi?" })).await.status, 200);
    assert_eq!(settled(&c, &id).await.last().unwrap()["status"], "done");
}

#[tokio::test]
async fn interrupted_group_is_closed_on_restart() {
    let c = Client::new().await;
    let (id, _) = group(&c, "parallel").await;
    c.app.engine.slow.store(true, Ordering::SeqCst);
    c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?" })).await;
    let again = App::load(c.app.path.clone(), Fake::default()).unwrap();
    assert_eq!(again.data.lock().unwrap().groups[0].messages[1].error.as_deref(), Some("terputus"));
}

#[tokio::test]
async fn group_members_are_checked() {
    let c = Client::new().await;
    let (id, ids) = group(&c, "parallel").await;
    for members in [json!([ids[0]]), json!([ids[0], ids[0]]), json!([ids[0], "tidak-ada"])] {
        let body = json!({ "name": "x", "mode": "parallel", "members": members });
        assert_eq!(c.post("/api/groups", body).await.json()["error"], "anggota_kurang");
    }
    c.call("DELETE", &format!("/api/accounts/{}", ids[1]), None).await;
    let reply = c.post(&format!("/api/groups/{id}/send"), json!({ "text": "Halo?" })).await;
    assert_eq!(reply.json()["error"], "anggota_kurang");
    assert!(c.app.data.lock().unwrap().groups[0].messages.is_empty());
}

#[tokio::test]
async fn alerts_name_the_account_and_respect_mute() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    let reply = || ActivityAlert {
        account: id.clone(),
        group: None,
        event: Alert::Replied("x".repeat(500)),
        seen: false,
    };
    c.app.engine.pending.lock().unwrap().push(reply());
    c.app.check_alerts().await;
    let toast = c.app.engine.toasts.lock().unwrap().pop().unwrap();
    assert_eq!(
        (toast.0.as_str(), toast.1.len(), toast.2),
        ("Kerja: Muse sudah membalas", 160, format!("akun={id}"))
    );

    let other = c.add("Riset").await;
    let group =
        c.post("/api/groups", json!({ "name": "Tim", "mode": "parallel", "members": [id, other] })).await;
    let group_id = group.json()["id"].as_str().unwrap().to_owned();
    c.app.engine.pending.lock().unwrap().push(ActivityAlert {
        account: id.clone(),
        group: Some(group_id.clone()),
        event: Alert::NeedsApproval,
        seen: false,
    });
    c.app.check_alerts().await;
    assert_eq!(c.app.engine.toasts.lock().unwrap().pop().unwrap().2, format!("grup={group_id}"));

    assert_eq!(c.call("PATCH", "/api/settings", Some(json!({ "mute": true }))).await.status, 200);
    let unread = c.call("GET", "/api/unread", None).await.json();
    assert_eq!(unread[&id]["count"], 1);
    c.app.engine.pending.lock().unwrap().push(reply());
    c.app.check_alerts().await;
    assert!(c.app.engine.toasts.lock().unwrap().is_empty());
    let path = format!("/api/accounts/{id}/read");
    c.post(&path, json!({ "revision": unread[&id]["revision"] })).await;
    let unread = c.call("GET", "/api/unread", None).await.json();
    assert_eq!(unread[&id]["count"], 2);
    c.post(&path, json!({ "revision": unread[&id]["revision"] })).await;
    assert_eq!(c.call("GET", "/api/unread", None).await.json(), json!({}));
}

#[tokio::test]
async fn prompts_are_managed_and_only_fill() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    assert_eq!(c.post("/api/prompts", json!({ "name": " ", "text": "x" })).await.status, 400);
    let prompt = c.post("/api/prompts", json!({ "name": "Ringkas", "text": "Ringkas ini:" })).await.json();
    let path = format!("/api/prompts/{}", prompt["id"].as_str().unwrap());
    let edit = json!({ "name": "Ringkas", "text": "Ringkas tiga poin:" });
    assert_eq!(c.call("PUT", &path, Some(edit)).await.status, 200);
    assert_eq!(c.get("/api/state").await.json()["prompts"][0]["text"], "Ringkas tiga poin:");

    let long = "a".repeat(60_000);
    let edit = json!({ "name": "Ringkas", "text": long });
    assert_eq!(c.call("PUT", &path, Some(edit)).await.json()["text"], long);
    let other = c.add("Panjang").await;
    for action in ["fill", "chat"] {
        let path = format!("/api/accounts/{other}/{action}");
        assert_eq!(c.post(&path, json!({ "text": long })).await.status, 200);
    }
    c.app.engine.filled.lock().unwrap().clear();
    c.app.engine.sent.lock().unwrap().clear();

    let fill = format!("/api/accounts/{id}/fill");
    assert_eq!(c.post(&fill, json!({ "text": "Ringkas" })).await.status, 200);
    assert_eq!(*c.app.engine.filled.lock().unwrap(), ["Ringkas"]);
    assert!(c.app.engine.sent.lock().unwrap().is_empty());

    assert_eq!(c.call("DELETE", &path, None).await.status, 200);
    assert_eq!(c.get("/api/state").await.json()["prompts"], json!([]));
}

#[tokio::test]
async fn failed_task_refresh_keeps_the_old_list() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    assert_eq!(c.get("/api/state").await.json()["accounts"][0]["tasks"], Value::Null);
    let path = format!("/api/accounts/{id}/tasks");
    assert_eq!(c.post(&path, json!({})).await.json()["tasks"]["items"][0]["title"], "Cek laporan");
    c.app.engine.broken.store(true, Ordering::SeqCst);
    assert_eq!(c.post(&path, json!({})).await.status, StatusCode::BAD_GATEWAY);
    let tasks = &c.get("/api/state").await.json()["accounts"][0]["tasks"];
    assert_eq!(tasks["items"][0]["repeat"], "Daily");
}

#[tokio::test]
async fn export_returns_messages() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    let reply = c.post(&format!("/api/accounts/{id}/export"), json!({})).await;
    assert_eq!(reply.json()["messages"][0]["text"], "resep soto");
}

/// API tiruan yang menjawab dengan kunci dan pesan yang diterimanya.
async fn fake_api() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let reply = |headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
        let key = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("tanpa kunci");
        let text = format!("{key}|{}|{}", body["model"], body["messages"][1]["content"]);
        Json(json!({ "choices": [{ "message": { "content": text } }] }))
    };
    let router = Router::new().route("/v1/chat/completions", post(reply));
    tokio::spawn(async move { axum::serve(listener, router).await });
    url
}

#[tokio::test]
async fn agent_joins_a_group_and_keeps_its_key_secret() {
    let c = Client::new().await;
    let url = fake_api().await;
    let body =
        json!({ "name": "Lokal", "kind": "api", "base_url": url, "model": "m:1", "key": "sk-rahasia" });
    let agent = c.post("/api/agents", body.clone()).await.json();
    assert_eq!(agent["has_key"], true);
    let account = c.add("Kerja").await;
    let members = json!([agent["id"], account]);
    let group =
        c.post("/api/groups", json!({ "name": "Campur", "mode": "parallel", "members": members })).await;
    let id = group.json()["id"].as_str().unwrap().to_string();
    let tricky = "Halo \"dunia\" \\ baris\nbaru 😀";
    assert_eq!(c.post(&format!("/api/groups/{id}/send"), json!({ "text": tricky })).await.status, 200);
    let messages = settled(&c, &id).await;
    let text = messages[1]["text"].as_str().unwrap();
    assert!(text.starts_with("Bearer sk-rahasia|\"m:1\"|"), "{text} {:?}", messages[1]["error"]);
    assert!(text.ends_with(&json!(tricky).to_string()[1..]), "{text}");
    assert_eq!(messages[2]["status"], "done");

    let saved = std::fs::read_to_string(&c.app.path).unwrap().replace(text, "");
    assert!(!saved.contains("\"sealed_key\": \"sk-"));
    assert!(!c.get("/api/state").await.text().contains("sealed"));

    // Mengganti alamat tanpa mengisi kunci lagi membuang kunci lama.
    let path = format!("/api/agents/{}", agent["id"].as_str().unwrap());
    let mut edit = body;
    edit["key"] = json!("");
    assert_eq!(c.call("PUT", &path, Some(edit.clone())).await.json()["has_key"], true);
    edit["base_url"] = json!(fake_api().await);
    assert_eq!(c.call("PUT", &path, Some(edit)).await.json()["has_key"], false);
    assert!(c.post(&format!("{path}/test"), json!({})).await.json()["reply"]
        .as_str()
        .unwrap()
        .starts_with("tanpa kunci"));

    assert_eq!(c.call("DELETE", &path, None).await.status, 200);
    assert_eq!(c.app.data.lock().unwrap().groups[0].members, [account]);
}

#[tokio::test]
async fn agent_fields_are_checked() {
    let c = Client::new().await;
    let agent = |kind: &str, url: &str, model: &str| json!({ "name": "x", "kind": kind, "base_url": url, "model": model });
    for (body, error) in [
        (agent("api", "http://contoh.com/v1", "m"), "alamat_api_tidak_sah"),
        (agent("api", "https://contoh.com/v1", ""), "alamat_api_tidak_sah"),
        (agent("claude", "", "--dangerously-skip-permissions"), "model_tidak_sah"),
        (agent("codex", "", "a b"), "model_tidak_sah"),
    ] {
        assert_eq!(c.post("/api/agents", body).await.json()["error"], error);
    }
}

#[tokio::test]
async fn unreachable_agent_fails_clearly() {
    let c = Client::new().await;
    let body = json!({ "name": "Mati", "kind": "api", "base_url": "http://127.0.0.1:9/v1", "model": "m" });
    let id = c.post("/api/agents", body).await.json()["id"].as_str().unwrap().to_string();
    let reply = c.post(&format!("/api/agents/{id}/test"), json!({})).await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY);
    assert!(reply.json()["error"].as_str().unwrap().starts_with("agen: "));
}

#[tokio::test]
async fn skill_folders_are_scanned() {
    let c = Client::new().await;
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in [
        ("b/SKILL.md", "---\nname: beta\n---\nIsi B"),
        ("a/dalam/skill.md", "---\nname: alfa\n---\nIsi A"),
        ("rusak/SKILL.md", "tanpa frontmatter"),
        ("README.md", "---\nname: bukan\n---\nx"),
    ] {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let reply = c.post("/api/skills/scan", json!({ "path": dir.path() })).await.json();
    let names: Vec<_> =
        reply["skills"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["alfa", "beta"]);
    let missing = c.post("/api/skills/scan", json!({ "path": dir.path().join("tidak-ada") })).await;
    assert_eq!(missing.json()["error"], "folder_tidak_ada");
}

#[tokio::test]
async fn vpn_settings_are_sealed_and_applied() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    let put = |body: Value| c.call("PUT", "/api/network", Some(body));
    let on = |kind: &str, config: &str| json!({ "enabled": true, "kind": kind, "country": "us", "config": config });
    assert_eq!(put(on("wireguard", "")).await.json()["error"], "vpn_belum_diatur");
    assert_eq!(put(on("wireguard", "halo")).await.json()["error"], "vpn_tidak_sah");
    assert_eq!(put(on("proxy", "socks5://u:p@h:1")).await.json()["error"], "proxy_tidak_sah");
    assert!(c.app.engine.network.lock().unwrap().0.is_none());

    let key = "BAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let file = format!("[Interface]\nPrivateKey = {key}\nAddress = 10.2.0.2/32\n[Peer]\nPublicKey = {}\nEndpoint = 203.0.113.5:51820", key.replace('B', "C"));
    assert_eq!(put(on("wireguard", &file)).await.status, 200);
    assert_eq!(c.app.engine.network.lock().unwrap().0, Some(("203.0.113.5:51820".into(), "US".into())));
    assert!(!std::fs::read_to_string(&c.app.path).unwrap().contains(key));
    let state = c.get("/api/state").await;
    assert_eq!(state.json()["network"]["configured"], true);
    assert!(!state.text().contains("sealed") && !state.text().contains("203.0.113.5"));

    let path = format!("/api/accounts/{id}");
    c.call("PATCH", &path, Some(json!({ "direct": true }))).await;
    assert_eq!(c.app.engine.network.lock().unwrap().1, std::slice::from_ref(&id));

    // Akun baru bisa langsung dibuka tanpa VPN, lalu pindah ke VPN tanpa dihapus.
    let new = c.post("/api/accounts", json!({ "alias": "Baru", "direct": true })).await.json();
    let new = new["id"].as_str().unwrap().to_string();
    assert_eq!(c.app.engine.network.lock().unwrap().1, [id.clone(), new.clone()]);
    c.call("PATCH", &format!("/api/accounts/{new}"), Some(json!({ "direct": false }))).await;
    let (plan, direct, _) = c.app.engine.network.lock().unwrap().clone();
    assert!(plan.is_some() && direct == [id]);

    // Berganti jenis tidak memakai isian lama.
    assert_eq!(put(on("proxy", "")).await.json()["error"], "vpn_belum_diatur");
    let off = json!({ "enabled": false, "kind": "wireguard", "country": "US" });
    assert_eq!(put(off).await.status, 200);
    assert!(c.app.engine.network.lock().unwrap().0.is_none());
    assert_eq!(c.post("/api/network/test", json!({})).await.json()["error"], "negara_lain");
}

#[tokio::test]
async fn account_vpn_is_sealed_local_only_and_overrides_global() {
    let c = Client::new().await;
    let (id, other) = (c.add("Kerja").await, c.add("Lain").await);
    let path = format!("/api/accounts/{id}/network");
    let put = |body: Value| c.call("PUT", &path, Some(body));
    let proxy = |config: &str| json!({ "kind": "proxy", "country": "sg", "config": config });
    assert_eq!(put(proxy("")).await.json()["error"], "vpn_belum_diatur");
    assert_eq!(put(proxy("https://h:1")).await.json()["error"], "proxy_tidak_sah");
    assert!(c.app.data.lock().unwrap().account_networks.is_empty());

    c.call("PATCH", &format!("/api/accounts/{id}"), Some(json!({ "direct": true }))).await;
    assert_eq!(put(proxy("socks5://203.0.113.7:1080")).await.status, 200);
    let own = || c.app.engine.network.lock().unwrap().clone();
    let expected = (id.clone(), ("socks5://203.0.113.7:1080".to_string(), "SG".to_string()));
    assert_eq!(own(), (None, vec![], vec![expected]), "berlaku walaupun VPN global mati");
    let state = c.get("/api/state").await;
    assert_eq!(state.json()["account_networks"][&id], json!({ "kind": "proxy", "country": "SG" }));
    assert!(!state.text().contains("sealed") && !state.text().contains("203.0.113.7"));
    assert!(!std::fs::read_to_string(&c.app.path).unwrap().contains("203.0.113.7"));

    // Pengaturan yang rusak menutup jalur, bukan membukanya.
    c.app.data.lock().unwrap().account_networks.get_mut(&id).unwrap().sealed_config = "rusak".into();
    c.app.apply_network().await;
    assert_eq!(own().2[0].1 .0, "socks5://127.0.0.1:1");

    assert_eq!(c.call("DELETE", &path, None).await.status, 200);
    assert!(own().2.is_empty());
    assert_eq!(
        c.call("PUT", "/api/accounts/tidak-ada/network", Some(proxy("socks5://h:1"))).await.status,
        404
    );

    put(proxy("socks5://203.0.113.7:1080")).await;
    assert_eq!(c.call("DELETE", &format!("/api/accounts/{id}"), None).await.status, 200);
    assert!(own().2.is_empty() && c.app.account(&other).is_ok());
}

#[tokio::test]
async fn account_xray_link_is_sealed_and_applied() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    let path = format!("/api/accounts/{id}/network");
    let put = |body: Value| c.call("PUT", &path, Some(body));
    let xray = |config: &str| json!({ "kind": "xray", "country": "sg", "config": config });
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let link = format!("vless://{uuid}@203.0.113.7:443?security=tls&sni=cdn.example.com&type=tcp");
    assert_eq!(put(xray("vless://bukan-uuid@h:443")).await.json()["error"], "xray_tidak_sah");
    assert_eq!(put(xray("halo")).await.json()["error"], "xray_tidak_sah");
    assert!(c.app.data.lock().unwrap().account_networks.is_empty());

    assert_eq!(put(xray(&link)).await.status, 200);
    let own = c.app.engine.network.lock().unwrap().clone();
    assert_eq!(own.2[0].1, (uuid.to_string(), "SG".to_string()));
    let state = c.get("/api/state").await;
    assert!(!state.text().contains("sealed") && !state.text().contains("203.0.113.7") && !state.text().contains(uuid));
}

#[tokio::test]
async fn waitlisted_account_moves_to_vpn_only_when_it_is_ready() {
    let c = Client::new().await;
    let new = c.post("/api/accounts", json!({ "alias": "Baru", "direct": true })).await.json();
    let id = new["id"].as_str().unwrap().to_string();
    let press = || c.app.engine.vpn_asked.lock().unwrap().push(id.clone());

    press();
    c.app.check_vpn_requests().await;
    assert!(c.app.account(&id).unwrap().direct && c.app.engine.shown.lock().unwrap().is_empty());

    c.app.engine.vpn_ready.store(true, Ordering::SeqCst);
    press();
    c.app.check_vpn_requests().await;
    assert!(!c.app.account(&id).unwrap().direct);
    assert!(c.app.engine.network.lock().unwrap().1.is_empty());
    assert_eq!(*c.app.engine.shown.lock().unwrap(), std::slice::from_ref(&id));
}

#[tokio::test]
async fn quota_and_session_alerts_fire_once_per_condition() {
    let c = Client::new().await;
    let id = c.add("Kerja").await;
    assert_eq!(c.post(&format!("/api/accounts/{id}/refresh"), json!({})).await.status, 200);
    // Batas 90: kuota mock 40% belum memicu apa pun.
    c.call("PATCH", "/api/settings", Some(json!({ "mute": false, "quota_alert_percent": 90 }))).await;
    c.app.check_quota_sessions();
    assert!(c.app.engine.toasts.lock().unwrap().is_empty());

    // Paket 95% >= batas 90: beritahu sekali, pemeriksaan kedua diam.
    c.app.update(|d| {
        d.accounts[0].quota.as_mut().unwrap().plan_used_percent = Some(95);
        Ok(())
    }).unwrap();
    c.app.check_quota_sessions();
    c.app.check_quota_sessions();
    let toasts = c.app.engine.toasts.lock().unwrap();
    assert_eq!(toasts.len(), 1);
    assert!(toasts[0].0.contains("95%"), "{:?}", toasts[0]);
    drop(toasts);

    // Paket penuh + tambahan penuh: kondisi baru "kuota habis".
    c.app.update(|d| {
        let q = d.accounts[0].quota.as_mut().unwrap();
        q.plan_used_percent = Some(100);
        q.extra_used_percent = Some(100);
        Ok(())
    }).unwrap();
    c.app.check_quota_sessions();
    let toasts = c.app.engine.toasts.lock().unwrap();
    assert_eq!(toasts.len(), 2);
    assert!(toasts[1].0.contains("habis"), "{:?}", toasts[1]);
    drop(toasts);

    // Sesi berakhir: beritahu sekali.
    c.app.update(|d| { d.accounts[0].logged_in = Some(false); Ok(()) }).unwrap();
    c.app.check_quota_sessions();
    c.app.check_quota_sessions();
    let toasts = c.app.engine.toasts.lock().unwrap();
    assert_eq!(toasts.len(), 3);
    assert!(toasts[2].0.contains("sesi"), "{:?}", toasts[2]);
    drop(toasts);

    // Batas 0 mematikan peringatan kuota; sesi tetap diberitahu bila diaktifkan.
    assert_eq!(c.call("PATCH", "/api/settings", Some(json!({ "mute": false, "quota_alert_percent": 0 }))).await.status, 200);
    c.app.update(|d| {
        d.accounts[0].logged_in = Some(true);
        d.accounts[0].quota.as_mut().unwrap().plan_used_percent = Some(100);
        Ok(())
    }).unwrap();
    c.app.check_quota_sessions();
    assert_eq!(c.app.engine.toasts.lock().unwrap().len(), 3);
    let state = c.get("/api/state").await.json();
    assert_eq!(state["quota_alert_percent"], 0);
    assert_eq!(state["alert_session_expired"], true);
}

#[tokio::test]
async fn healthcheck_reports_each_account_without_stopping() {
    let c = Client::new().await;
    let ok = c.add("Sehat").await;
    c.add("Mati").await;
    assert_eq!(c.post(&format!("/api/accounts/{ok}/refresh"), json!({})).await.status, 200);
    // Remote (HP) tidak boleh menjalankan healthcheck.
    let remote = c.raw(c.request("POST", "/api/accounts/healthcheck", REMOTE, Some(json!({})))).await;
    assert_eq!(remote.status, StatusCode::FORBIDDEN);

    c.app.engine.expired.store(true, Ordering::SeqCst);
    let reply = c.post("/api/accounts/healthcheck", json!({})).await;
    assert_eq!(reply.status, 200);
    let rows = reply.json();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["id"], ok);
    assert_eq!(rows[0]["status"], "perlu_login");

    // Satu akun gagal dibaca tidak menghentikan akun lain.
    c.app.engine.expired.store(false, Ordering::SeqCst);
    c.app.engine.broken.store(true, Ordering::SeqCst);
    let rows = c.post("/api/accounts/healthcheck", json!({})).await.json();
    assert_eq!(rows[1]["status"], "gagal");
    assert!(rows[1]["detail"].as_str().unwrap().contains("halaman_berubah"));
}

#[tokio::test]
async fn damaged_vpn_settings_still_block_direct_access() {
    let c = Client::new().await;
    c.app
        .update(|d| {
            d.network = Network { enabled: true, sealed_config: "rusak".into(), ..Default::default() };
            Ok(())
        })
        .unwrap();
    c.app.apply_network().await;
    assert!(c.app.engine.network.lock().unwrap().0.is_some());
}
