#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cpui::Options;
use cpui_desktop::{Acquired, SingleInstance};
use meshlink_app::{AppController, AppState, MeshLinkApp};
use meshlink_core::ConfigStorage;
use std::io::Write;
use std::path::PathBuf;

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join("MeshLink");
        let _ = std::fs::create_dir_all(&dir);
        let log_path = dir.join("crash.log");
        let thread_name = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let timestamp = chrono::Utc::now().to_rfc3339();
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(
                file,
                "[{timestamp}] thread={thread_name} location={location} panic={payload}"
            );
        }
        default_hook(info);
    }));
}

fn main() -> Result<(), cpui::Error> {
    install_panic_hook();
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let instance = match SingleInstance::acquire("io.meshlink.client") {
        Ok(Acquired::Held(inst)) => Some(inst),
        Ok(Acquired::Forwarded) => return Ok(()),
        Err(err) => {
            log::warn!("SingleInstance unavailable: {err}");
            None
        }
    };

    let wintun_err = meshlink_app::platform::wintun::ensure_wintun_loaded().err();
    if let Some(ref err) = wintun_err {
        log::error!("Failed to initialize embedded wintun.dll: {err:#}");
    }

    let storage = ConfigStorage::open_default();
    let config = storage.load().unwrap_or_default();
    let controller = AppController::new(&config, storage).ok();
    let mut state = AppState::new(config);
    state.push_log("MeshLink started");
    if let Some(err) = wintun_err {
        state.push_log(format!("Warning: wintun.dll init failed: {err:#}"));
    }

    let app = MeshLinkApp::new(state, controller, instance);
    let options = Options::new("MeshLink")
        .size(1060, 700)
        .min_size(840, 560);
    cpui::run(options, app)
}
