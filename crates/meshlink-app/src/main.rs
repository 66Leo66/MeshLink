#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cpui::Options;
use cpui_desktop::{Acquired, SingleInstance};
use meshlink_app::{AppController, AppState, MeshLinkApp};
use meshlink_core::ConfigStorage;

fn main() -> Result<(), cpui::Error> {
    let instance = match SingleInstance::acquire("io.meshlink.client") {
        Ok(Acquired::Held(inst)) => Some(inst),
        Ok(Acquired::Forwarded) => return Ok(()),
        Err(err) => {
            log::warn!("SingleInstance unavailable: {err}");
            None
        }
    };

    if let Err(err) = meshlink_app::platform::wintun::ensure_wintun_loaded() {
        log::error!("Failed to initialize embedded wintun.dll: {err:#}");
    }

    let storage = ConfigStorage::open_default();
    let config = storage.load().unwrap_or_default();
    let controller = AppController::new(&config, storage).ok();
    let mut state = AppState::new(config);
    state.push_log("MeshLink started");

    let app = MeshLinkApp::new(state, controller, instance);
    let options = Options::new("MeshLink")
        .size(1060, 700)
        .min_size(840, 560);
    cpui::run(options, app)
}
