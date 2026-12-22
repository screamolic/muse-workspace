//! Program tray yang memegang sesi Muse dan melayani web serta Android.
#![windows_subsystem = "windows"]

mod agents;
mod api;
mod assets;
mod dpapi;
mod engine;
mod groups;
mod muse;
mod net;
mod relay;
mod view;
mod xray;

use api::{App, PORT};
use engine::Engine;
use muse::MuseEngine;
use std::{error::Error, fs, os::windows::process::CommandExt, path::PathBuf, sync::Arc, time::Duration};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, RunEvent,
};

type Server = Arc<App<MuseEngine>>;

fn data_dir(app: &AppHandle) -> tauri::Result<PathBuf> {
    match std::env::var_os("MUSE_WORKSPACE_DIR") {
        Some(dir) => Ok(dir.into()),
        None => app.path().app_local_data_dir(),
    }
}

/// Notifikasi Windows; mengkliknya membuka web di browser bawaan.
// shortcut: lewat PowerShell, sekitar setengah detik per notifikasi; pakai pustaka WinRT bila perlu lebih cepat
fn toast(title: &str, body: &str, hash: &str) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let result = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            include_str!("toast.ps1"),
        ])
        .env("MW_TITLE", title.replace('\0', ""))
        .env("MW_BODY", body.replace('\0', ""))
        .env("MW_URL", format!("http://localhost:{PORT}/#{hash}"))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(e) = result {
        eprintln!("notifikasi gagal: {e}");
    }
}

/// Membuka web dengan kode sekali pakai, agar browser di laptop langsung terhubung.
fn open_web(app: &AppHandle, tab: &str) {
    let code = app.state::<Server>().new_code();
    if let Err(e) = open::that(format!("http://localhost:{PORT}/#code={code}&tab={tab}")) {
        eprintln!("gagal membuka browser: {e}");
    }
}

/// Nama laptop ini di Tailscale, misalnya `laptop.contoh.ts.net`.
fn tailscale_host() -> Option<String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("tailscale")
        .args(["status", "--json"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let status: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    if status["BackendState"] != "Running" {
        return None;
    }
    let name = status["Self"]["DNSName"].as_str()?.trim_end_matches('.').to_ascii_lowercase();
    name.ends_with(".ts.net").then_some(name)
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let dir = data_dir(app)?;
    let profiles = dir.join("profiles");
    fs::create_dir_all(&profiles)?;
    let server: Server = App::load(dir.join("data.json"), MuseEngine::new(app.clone(), profiles))?;
    let listener = tauri::async_runtime::block_on(tokio::net::TcpListener::bind(("127.0.0.1", PORT)))
        .map_err(|e| format!("port {PORT} tidak bisa dipakai: {e}"))?;
    app.manage(server.clone());
    // Sebelum akun mana pun dibuka.
    tauri::async_runtime::block_on(server.apply_network());

    let router = api::router(server.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("server berhenti: {e}");
        }
    });
    let first_run = !server.has_devices();
    tauri::async_runtime::spawn(api::watch(server.clone()));
    tauri::async_runtime::spawn(async move {
        loop {
            if let Ok(host) = tokio::task::spawn_blocking(tailscale_host).await {
                server.set_remote_host(host);
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });

    let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
    let menu = Menu::with_items(
        app,
        &[
            &item("akun", "Buka muse-workspace")?,
            &item("pengaturan", "Hubungkan perangkat")?,
            &item("keluar", "Keluar")?,
        ],
    )?;
    TrayIconBuilder::new()
        .icon(app.default_window_icon().ok_or("ikon tidak ditemukan")?.clone())
        .tooltip("muse-workspace")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "keluar" => app.exit(0),
            tab => open_web(app, tab),
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::DoubleClick { .. } = event {
                open_web(tray.app_handle(), "akun");
            }
        })
        .build(app)?;
    if first_run {
        open_web(app, "akun");
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| open_web(app, "akun")))
        .setup(|app| {
            if let Err(e) = setup(app.handle()) {
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("muse-workspace gagal dimulai")
                    .set_description(e.to_string())
                    .show();
                std::process::exit(1);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("muse-workspace gagal dimulai")
        .run(|app, event| {
            if let (RunEvent::Exit, Some(server)) = (&event, app.try_state::<Server>()) {
                tauri::async_runtime::block_on(server.engine.set_network(net::Routes::default()));
            }
            // Tanpa jendela pun program tetap hidup di tray.
            if let RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
}
