//! Tautan vmess:// dan vless:// menjadi konfigurasi Xray dengan satu SOCKS5 lokal.
//! Tautan adalah satu-satunya masukan; bentuknya diperiksa ketat, jadi tautan tidak bisa menyuntikkan inbound,
//! routing, atau outbound lain di luar satu jalur proxy itu.

use serde_json::{json, Value};
use std::collections::HashMap;

/// Konfigurasi Xray yang sudah terjemahan, siap ditulis sebagai berkas sementara.
#[derive(Debug, Clone, PartialEq)]
pub struct Xray {
    outbound: Value,
    /// UUID pemakai, dirujuk lewat variabel lingkungan agar tidak tertulis di disk.
    uuid: String,
}

const UUID_LEN: usize = 36;

fn query(url: &tauri::Url) -> HashMap<String, String> {
    url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

fn uuid_ok(text: &str) -> bool {
    // Xray menerima tanpa tanda pisah; tautan subscription tidak selalu menulisnya.
    let plain: String = text.chars().filter(|c| *c != '-').collect();
    plain.len() == 32 && plain.chars().all(|c| c.is_ascii_hexdigit())
}

fn host_of(url: &tauri::Url) -> Option<String> {
    let host = url.host_str()?.trim();
    if host.is_empty() || host.chars().any(|c| c.is_ascii_whitespace() || c.is_ascii_control()) {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn stream(text: &str, q: &HashMap<String, String>) -> Option<Value> {
    let network = q.get("type").map_or("tcp", String::as_str).to_ascii_lowercase();
    let security = q.get("security").map_or("", String::as_str).to_ascii_lowercase();
    let name = q.get("sni").or_else(|| q.get("host")).cloned().unwrap_or_default();
    let (tls, mut ss) = match security.as_str() {
        "" | "none" => (false, json!({ "network": network })),
        "tls" => (true, json!({ "network": network, "security": "tls" })),
        "reality" => (true, json!({ "network": network, "security": "reality" })),
        _ => return None,
    };
    if security == "reality" {
        // Tanpa pbk tautan tidak bisa dipakai; sni boleh diganti host target.
        let public = q.get("pbk").filter(|v| !v.is_empty())?;
        let server = q.get("sni").or_else(|| q.get("host")).map_or(text, String::as_str);
        let mut reality = json!({
            "fingerprint": q.get("fp").cloned().unwrap_or_default(),
            "publicKey": public, "shortId": q.get("sid").cloned().unwrap_or_default(),
        });
        reality["serverName"] = json!(server);
        if let Some(spider) = q.get("spx") {
            reality["spiderX"] = json!(spider);
        }
        if let Some(mldsa) = q.get("pqv").filter(|v| !v.is_empty()).or_else(|| q.get("pqm").filter(|v| !v.is_empty())) {
            reality["mldsa65Verify"] = json!(mldsa);
        }
        reality.as_object_mut()?.retain(|_, v| !v.as_str().is_some_and(str::is_empty));
        // `fp` dan `spx` yang kosong berarti memakai bawaan Xray, jadi jangan ditulis.
        ss["realitySettings"] = reality;
    }
    // Transport tetap ditulis untuk Reality juga (mis. REALITY over WS tidak umum, tapi tcp tetap default).
    if tls && security != "reality" {
        let mut settings = json!({ "allowInsecure": q.get("allowInsecure").map_or(false, |v| matches!(v.as_str(), "1" | "true")) });
        if !name.is_empty() {
            settings["serverName"] = json!(name);
        }
        if let Some(alpn) = q.get("alpn") {
            settings["alpn"] = json!(alpn.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>());
        }
        ss["tlsSettings"] = settings;
    }
    transport(&mut ss, &network, q, &name, text)?;
    Some(ss)
}

fn transport(ss: &mut Value, network: &str, q: &HashMap<String, String>, name: &str, text: &str) -> Option<()> {
    let path = q.get("path").cloned().unwrap_or_default();
    match network {
        "tcp" => {
            if q.get("headerType").is_some_and(|h| h.eq_ignore_ascii_case("http")) {
                let host = if name.is_empty() { text } else { name };
                ss["tcpSettings"] = json!({
                    "header": { "type": "http", "request": { "path": [if path.is_empty() { "/" } else { &path }], "headers": { "Host": [host] } } },
                });
            }
        }
        "ws" => {
            let mut settings = json!({ "path": if path.is_empty() { "/" } else { &path } });
            if !name.is_empty() {
                settings["headers"] = json!({ "Host": name });
            }
            ss["wsSettings"] = settings;
        }
        "grpc" => {
            let service = q.get("serviceName").cloned().unwrap_or_default();
            if service.is_empty() {
                return None;
            }
            ss["grpcSettings"] = json!({ "serviceName": service, "multiMode": q.get("mode").is_some_and(|m| m.eq_ignore_ascii_case("multi")) });
        }
        "xhttp" => {
            let mut settings = json!({ "path": if path.is_empty() { "/" } else { &path }, "mode": q.get("mode").cloned().unwrap_or_else(|| "auto".into()) });
            if !name.is_empty() {
                settings["host"] = json!(name);
            }
            if let Some(extra) = q.get("extra") {
                settings["extra"] = serde_json::from_str::<Value>(extra).ok()?;
            }
            ss["xhttpSettings"] = settings;
        }
        "httpupgrade" => {
            let mut settings = json!({ "path": if path.is_empty() { "/" } else { &path } });
            if !name.is_empty() {
                settings["host"] = json!(name);
            }
            ss["httpupgradeSettings"] = settings;
        }
        "h2" | "xhttp-h2" => {
            ss["network"] = json!("xhttp");
            let mut settings = json!({ "path": if path.is_empty() { "/" } else { &path }, "mode": q.get("mode").cloned().unwrap_or_else(|| "stream-one".into()) });
            if !name.is_empty() {
                settings["host"] = json!(name);
            }
            ss["xhttpSettings"] = settings;
        }
        "kcp" => {
            ss["kcpSettings"] = json!({ "header": { "type": q.get("headerType").cloned().unwrap_or_default() }, "seed": q.get("seed").cloned().unwrap_or_default() });
        }
        "splithttp" => {
            // Nama lama xhttp di tautan subscription.
            ss["network"] = json!("xhttp");
            let mut settings = json!({ "path": if path.is_empty() { "/" } else { &path }, "mode": q.get("mode").cloned().unwrap_or_else(|| "auto".into()) });
            if !name.is_empty() {
                settings["host"] = json!(name);
            }
            if let Some(extra) = q.get("extra") {
                settings["extra"] = serde_json::from_str::<Value>(extra).ok()?;
            }
            ss["xhttpSettings"] = settings;
        }
        _ => return None,
    }
    Some(())
}

fn json_obj(text: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(text.bom_trim()).ok()?;
    value.as_object()?;
    Some(value)
}

trait BomTrim {
    fn bom_trim(&self) -> &str;
}

impl BomTrim for str {
    fn bom_trim(&self) -> &str {
        self.trim_start_matches('\u{feff}')
    }
}

impl Xray {
    /// Menerjemahkan satu tautan. Mengembalikan `None` untuk tautan yang tidak sah.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (out, uuid) = if let Some(rest) = text.strip_prefix("vless://") {
            Self::vless(rest)?
        } else if let Some(rest) = text.strip_prefix("vmess://") {
            Self::vmess(rest)?
        } else {
            return None;
        };
        Some(Self { outbound: out, uuid })
    }

    fn vless(rest: &str) -> Option<(Value, String)> {
        let url = tauri::Url::parse(&format!("vless://{rest}")).ok()?;
        let id = url.username();
        if !uuid_ok(id) || id.len() != UUID_LEN {
            return None;
        }
        let host = host_of(&url)?;
        let port = url.port()?;
        let q = query(&url);
        let mut user = json!({ "id": id, "encryption": q.get("encryption").cloned().unwrap_or_else(|| "none".into()) });
        if user["encryption"].as_str() != Some("none") {
            return None;
        }
        if let Some(flow) = q.get("flow").filter(|f| !f.is_empty()) {
            if !["xtls-rprx-vision", "xtls-rprx-vision-udp443"].contains(&flow.as_str()) {
                return None;
            }
            user["flow"] = json!(flow);
        }
        user["id"] = json!("$MW_UUID");
        Some((json!({
            "protocol": "vless",
            "settings": { "vnext": [{ "address": host, "port": port, "users": [user] }] },
            "streamSettings": stream(&host, &q)?,
        }), id.to_string()))
    }

    fn vmess(rest: &str) -> Option<(Value, String)> {
        let decoded = base64_decode(rest)?;
        let obj = json_obj(&decoded)?;
        let field = |key: &str| obj.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let id = field("id");
        if !uuid_ok(&id) || id.len() != UUID_LEN {
            return None;
        }
        let host = field("add");
        if host.is_empty() || host.chars().any(|c| c.is_ascii_whitespace() || c.is_ascii_control()) {
            return None;
        }
        let port: u16 = field("port").trim().parse().ok()?;
        let alter: u64 = if field("aid").is_empty() { 0 } else { field("aid").trim().parse().ok()? };
        let security_field = {
            let s = field("scy");
            if s.is_empty() { "auto".to_string() } else { s }
        };
        if !["auto", "aes-128-gcm", "chacha20-poly1305", "none", "zero"].contains(&security_field.as_str()) {
            return None;
        }
        let mut q: HashMap<String, String> = HashMap::new();
        let put = |q: &mut HashMap<String, String>, key: &str, value: String| {
            if !value.is_empty() {
                q.insert(key.into(), value);
            }
        };
        put(&mut q, "type", if field("net").is_empty() { "tcp".into() } else { field("net").to_ascii_lowercase() });
        put(&mut q, "security", if field("tls").eq_ignore_ascii_case("tls") { "tls".into() } else { String::new() });
        put(&mut q, "host", field("host"));
        put(&mut q, "path", field("path"));
        put(&mut q, "sni", field("sni"));
        put(&mut q, "alpn", field("alpn"));
        put(&mut q, "headerType", field("type"));
        put(&mut q, "allowInsecure", field("insecure"));
        let uuid = id.clone();
        Some((json!({
            "protocol": "vmess",
            "settings": { "vnext": [{ "address": host, "port": port, "users": [{ "id": "$MW_UUID", "alterId": alter, "security": security_field }] }] },
            "streamSettings": stream(&field("host"), &q)?,
        }), uuid))
    }

    /// UUID pemakai, dirujuk lewat variabel lingkungan `$MW_UUID` di konfigurasi.
    pub fn uuid(&self) -> &str {
        &self.uuid
    }

    /// Konfigurasi lengkap: satu SOCKS5 lokal tanpa UDP, satu outbound proxy, routing yang mengunci keduanya.
    pub fn config(&self, port: u16) -> String {
        let value = json!({
            "log": { "loglevel": "warning" },
            "inbounds": [{
                "tag": "socks-in", "listen": "127.0.0.1", "port": port, "protocol": "socks",
                "settings": { "auth": "noauth", "udp": false },
            }],
            "outbounds": [self.outbound.clone()],
            "routing": { "rules": [{ "type": "field", "inboundTag": ["socks-in"], "outboundTag": "proxy" }] },
        });
        let mut text = value.to_string();
        text.push('\n');
        text
    }
}

fn base64_decode(text: &str) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let cleaned: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = STANDARD.decode(cleaned.as_bytes()).ok().or_else(|| {
        let padded = format!("{}{}", cleaned, "=".repeat((4 - cleaned.len() % 4) % 4));
        STANDARD.decode(padded.as_bytes()).ok()
    })?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    const UUID: &str = "123e4567-e89b-12d3-a456-426614174000";

    fn vmess_link(obj: Value) -> String {
        format!("vmess://{}", STANDARD.encode(obj.to_string()))
    }

    #[test]
    fn vless_tcp_tls_is_translated() {
        let link = format!("vless://{UUID}@Example.COM:443?security=tls&sni=cdn.example.com&type=tcp#nama");
        let x = Xray::parse(&link).unwrap();
        let cfg: Value = serde_json::from_str(&x.config(4000)).unwrap();
        assert_eq!(cfg["inbounds"][0]["settings"]["udp"], false);
        assert_eq!(cfg["outbounds"][0]["settings"]["vnext"][0]["address"], "example.com");
        assert_eq!(cfg["outbounds"][0]["streamSettings"]["tlsSettings"]["serverName"], "cdn.example.com");
        assert_eq!(cfg["routing"]["rules"][0]["outboundTag"], "proxy");
    }

    #[test]
    fn vless_reality_and_vision_are_kept() {
        let link = format!("vless://{UUID}@h:443?security=reality&pbk=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&sid=ab12&fp=chrome&flow=xtls-rprx-vision&type=tcp");
        let x = Xray::parse(&link).unwrap();
        let cfg: Value = serde_json::from_str(&x.config(4000)).unwrap();
        let ss = &cfg["outbounds"][0]["streamSettings"];
        assert_eq!(ss["security"], "reality");
        assert_eq!(ss["realitySettings"]["fingerprint"], "chrome");
        assert_eq!(cfg["outbounds"][0]["settings"]["vnext"][0]["users"][0]["flow"], "xtls-rprx-vision");
    }

    #[test]
    fn vless_ws_host_and_path_are_kept() {
        let link = format!("vless://{UUID}@h:443?security=tls&type=ws&host=ws.example.com&path=%2Fchat#x");
        let x = Xray::parse(&link).unwrap();
        let cfg: Value = serde_json::from_str(&x.config(4000)).unwrap();
        let ss = &cfg["outbounds"][0]["streamSettings"];
        assert_eq!(ss["network"], "ws");
        assert_eq!(ss["wsSettings"]["headers"]["Host"], "ws.example.com");
        assert_eq!(ss["wsSettings"]["path"], "/chat");
    }

    #[test]
    fn vmess_json_is_translated() {
        let link = vmess_link(json!({
            "v": "2", "ps": "n", "add": "vm.example.com", "port": "443", "id": UUID,
            "aid": "0", "scy": "auto", "net": "ws", "type": "none", "host": "ws.example.com",
            "path": "/p", "tls": "tls", "sni": "ws.example.com",
        }));
        let x = Xray::parse(&link).unwrap();
        let cfg: Value = serde_json::from_str(&x.config(4000)).unwrap();
        let out = &cfg["outbounds"][0];
        assert_eq!(out["protocol"], "vmess");
        assert_eq!(out["settings"]["vnext"][0]["address"], "vm.example.com");
        assert_eq!(out["settings"]["vnext"][0]["port"], 443);
        assert_eq!(out["streamSettings"]["wsSettings"]["headers"]["Host"], "ws.example.com");
    }

    #[test]
    fn invalid_links_are_refused() {
        for bad in [
            "",
            "halo",
            "ss://abc",
            "vless://bukan-uuid@h:443",
            "vless://123e4567e89b12d3a456426614174000@h:443",
            &format!("vless://{UUID}@h"),
            &format!("vless://{UUID}@h:443?encryption=mlkem768x25519"),
            &format!("vless://{UUID}@h:443?flow=aneh"),
            &format!("vless://{UUID}@h:443?security=reality"),
            &format!("vless://{UUID}@h:443?type=aneh"),
        ] {
            assert!(Xray::parse(bad).is_none(), "{bad}");
        }
        assert!(Xray::parse(&vmess_link(json!({ "id": "x", "add": "h", "port": "1" }))).is_none());
        let mut link = vmess_link(json!({ "id": UUID, "add": "h", "port": "443" }));
        link.push_str("\nline2");
        assert!(Xray::parse(&link).is_none());
    }

    #[test]
    fn config_has_only_the_one_proxy_outbound() {
        let link = format!("vless://{UUID}@h:443?security=none&type=tcp");
        let cfg: Value = serde_json::from_str(&Xray::parse(&link).unwrap().config(1)).unwrap();
        assert_eq!(cfg["outbounds"].as_array().unwrap().len(), 1);
        assert!(cfg.get("policy").is_none() && cfg["routing"]["rules"][0]["inboundTag"][0] == "socks-in");
    }

    #[test]
    fn uuid_stays_out_of_the_config_file() {
        let link = format!("vless://{UUID}@h:443?security=none&type=tcp");
        let x = Xray::parse(&link).unwrap();
        assert_eq!(x.uuid(), UUID);
        assert!(!x.config(1).contains(UUID), "UUID tidak boleh tertulis di berkas");
        assert!(x.config(1).contains("$MW_UUID"));
    }
}
