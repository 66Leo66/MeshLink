#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cpui::Options;
use cpui_desktop::{Acquired, SingleInstance};
use meshlink_app::{AppController, AppState, MeshLinkApp};
use meshlink_core::ConfigStorage;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
fn show_crash_dialog(title: &str, body: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SYSTEMMODAL, MessageBoxW,
    };
    let title_w: Vec<u16> = std::ffi::OsStr::new(title)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let body_w: Vec<u16> = std::ffi::OsStr::new(body)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: both slices are valid NUL-terminated UTF-16 strings alive for the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SYSTEMMODAL,
        );
    }
}

fn install_panic_hook() {
    static DIALOG_SHOWN: AtomicBool = AtomicBool::new(false);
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
        let version = env!("CARGO_PKG_VERSION");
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
        let backtrace = std::backtrace::Backtrace::force_capture();
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(
                file,
                "=== MeshLink v{version} crash @ {timestamp} ===\nthread={thread_name}\nlocation={location}\npanic={payload}\nbacktrace:\n{backtrace}\n"
            );
        }

        if !DIALOG_SHOWN.swap(true, Ordering::SeqCst) {
            let short_payload = if payload.len() > 360 {
                let mut end = 360;
                while !payload.is_char_boundary(end) {
                    end -= 1;
                }
                format!("{}…", &payload[..end])
            } else {
                payload.clone()
            };
            let body = format!(
                "MeshLink v{version} ran into an unexpected error and needs to close.\n\
                 MeshLink v{version} 遇到意外错误，需要关闭。\n\n\
                 Error / 错误: {short_payload}\n\
                 Location / 位置: {location}\n\
                 Thread / 线程: {thread_name}\n\n\
                 Full log saved to / 完整日志已保存至:\n{}\n\n\
                 Please screenshot this window or send crash.log to the host/developer so it can be fixed quickly.\n\
                 请截图此窗口或发送 crash.log 文件给开发者以便快速修复。",
                log_path.display()
            );
            #[cfg(windows)]
            show_crash_dialog("MeshLink Error / 程序异常", &body);
            #[cfg(not(windows))]
            let _ = body;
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
    let (config, controller) = match storage.load().and_then(|cfg| {
        let controller = AppController::new(&cfg, storage)?;
        Ok((cfg, controller))
    }) {
        Ok(ready) => ready,
        Err(error) => {
            let message = format!(
                "MeshLink 无法启动，现有配置未被覆盖。\nMeshLink could not start. Your configuration was not overwritten.\n\n{error}"
            );
            #[cfg(windows)]
            show_crash_dialog("MeshLink", &message);
            #[cfg(not(windows))]
            eprintln!("{message}");
            return Ok(());
        }
    };
    let mut state = AppState::new(config);
    state.push_log("MeshLink started");
    if let Some(err) = wintun_err {
        state.push_log(format!("Warning: wintun.dll init failed: {err:#}"));
    }

    let app = MeshLinkApp::new(state, Some(controller), instance);
    let options = Options::new("MeshLink").size(1060, 700).min_size(840, 560);
    cpui::run(options, app)
}
