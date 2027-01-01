pub mod charts;
pub mod home;
pub mod nodes;
pub mod profiles;
pub mod settings;
pub mod speedtest;

use crate::controller::{AppController, UiCommand};
use crate::i18n::{self, ResolvedLang};
use crate::state::{AppState, Page};
use crate::theme::{STATUS_CONNECTED, STATUS_CONNECTING, STATUS_DISCONNECTED, STATUS_ERROR};
use cpui::{App, AppControl, Appearance, Color, IconName, Sizing, Theme, Ui, Window};
use cpui_desktop::{Acquired, SingleInstance, Tray, TrayEvent, TrayItem, TrayMenu};
use meshlink_core::{ConnectionState, ThemeMode};

const IPERF3_DIALOG_KEY: &str = "incoming_iperf3_prompt";

/// Returns whether clicking X on the main window should hide to tray instead of quitting.
pub fn should_minimize_to_tray(
    window: Window,
    force_quit: bool,
    minimize_pref: bool,
    has_tray: bool,
    conn: &ConnectionState,
) -> bool {
    window == Window::MAIN
        && !force_quit
        && minimize_pref
        && has_tray
        && (conn.is_connected() || conn.is_busy())
}

pub struct MeshLinkApp {
    pub state: AppState,
    pub controller: Option<AppController>,
    pub single_instance: Option<SingleInstance>,
    pub tray: Option<Tray>,
    tray_tried: bool,
    applied_theme: Option<ThemeMode>,
    applied_lang: Option<ResolvedLang>,
    pub pending_cmds: Vec<UiCommand>,
    last_dialog_open: bool,
    pub hide_main_requested: bool,
    last_tray_key: String,
    pub force_quit: bool,
}

impl MeshLinkApp {
    pub fn new(
        state: AppState,
        controller: Option<AppController>,
        single_instance: Option<SingleInstance>,
    ) -> Self {
        Self {
            state,
            controller,
            single_instance,
            tray: None,
            tray_tried: false,
            applied_theme: None,
            applied_lang: None,
            pending_cmds: Vec::new(),
            last_dialog_open: false,
            hide_main_requested: false,
            last_tray_key: String::new(),
            force_quit: false,
        }
    }

    pub fn new_headless(state: AppState) -> Self {
        Self::new(state, None, None)
    }

    pub fn queue(&mut self, cmd: UiCommand) {
        self.pending_cmds.push(cmd);
    }

    fn flush_commands(&mut self) {
        let cmds: Vec<UiCommand> = self.pending_cmds.drain(..).collect();
        if let Some(ctrl) = &self.controller {
            for cmd in cmds {
                ctrl.dispatch(&mut self.state, cmd);
            }
        } else {
            // Headless test fallback: apply basic local state mutations directly.
            for cmd in cmds {
                match cmd {
                    UiCommand::SetPeerRelayDisallowed {
                        peer_key,
                        disallowed,
                    } => {
                        if disallowed {
                            self.state.disallowed_relays.insert(peer_key.clone());
                        } else {
                            self.state.disallowed_relays.remove(&peer_key);
                        }
                        if let Some(n) = self
                            .state
                            .snapshot
                            .nodes
                            .iter_mut()
                            .find(|n| n.id == peer_key)
                        {
                            n.disallowed_as_relay = disallowed;
                        }
                    }
                    UiCommand::RespondIperf3 { .. } => {
                        self.state.incoming_prompt = None;
                    }
                    _ => {}
                }
            }
        }
    }

    fn ensure_tray(&mut self, app: &mut AppControl<'_>) {
        if self.tray_tried || self.controller.is_none() {
            return;
        }
        self.tray_tried = true;
        if let Some(icon) = make_tray_icon() {
            if let Ok(tray) = Tray::new("io.meshlink.client", &icon) {
                tray.wake_with(app.waker());
                let s = self.state.strings();
                tray.set_tooltip(&s.tray_tooltip(&self.state.connection));
                tray.set_menu(&self.build_tray_menu());
                self.tray = Some(tray);
            }
        }
    }

    fn build_tray_menu(&self) -> TrayMenu {
        let s = self.state.strings();
        let connected = self.state.connection.is_connected();
        let toggle_label = if connected {
            s.tray_disconnect
        } else {
            s.tray_connect
        };
        TrayMenu::new()
            .item(TrayItem::new("show", s.tray_show))
            .item(TrayItem::new("toggle", toggle_label))
            .separator()
            .item(TrayItem::new("quit", s.tray_quit))
    }
}

fn make_tray_icon() -> Option<cpui::Bitmap> {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = (y * size + x) * 4;
            if dist <= 13.0 {
                rgba[idx] = 15;
                rgba[idx + 1] = 23;
                rgba[idx + 2] = 42;
                rgba[idx + 3] = 255;
            }
            if dist <= 6.0 {
                rgba[idx] = 56;
                rgba[idx + 1] = 189;
                rgba[idx + 2] = 248;
                rgba[idx + 3] = 255;
            }
        }
    }
    cpui::Bitmap::from_rgba(size as u32, size as u32, rgba)
}

pub fn rgb(c: (u8, u8, u8)) -> Color {
    Color::hex((u32::from(c.0) << 16) | (u32::from(c.1) << 8) | u32::from(c.2))
}

impl App for MeshLinkApp {
    fn close_requested(&mut self, window: Window) -> bool {
        if should_minimize_to_tray(
            window,
            self.force_quit,
            self.state.config.preferences.minimize_to_tray,
            self.tray.is_some(),
            &self.state.connection,
        ) {
            self.hide_main_requested = true;
            self.state.push_log("Minimized to system tray");
            return false;
        }
        if window == Window::MAIN {
            self.force_quit = true;
            self.queue(UiCommand::Shutdown);
            self.flush_commands();
        }
        true
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if self.hide_main_requested {
            self.hide_main_requested = false;
            app.hide_window(Window::MAIN);
        }

        if let Some(ctrl) = &self.controller {
            ctrl.set_waker(app.waker());
            ctrl.drain_updates(&mut self.state);
        }

        if let Some(inst) = &self.single_instance {
            inst.wake_with(app.waker());
            let activations: Vec<_> = inst.activations().collect();
            if !activations.is_empty() {
                app.show_window(Window::MAIN);
                app.focus_window(Window::MAIN);
            }
        }

        self.ensure_tray(app);
        let tray_events: Vec<_> = self.tray.iter().flat_map(Tray::events).collect();
        for ev in tray_events {
            match ev {
                TrayEvent::Clicked => {
                    app.show_window(Window::MAIN);
                    app.focus_window(Window::MAIN);
                }
                TrayEvent::Menu(id) if id == "show" => {
                    app.show_window(Window::MAIN);
                    app.focus_window(Window::MAIN);
                }
                TrayEvent::Menu(id) if id == "toggle" => {
                    if self.state.connection.is_connected() {
                        self.queue(UiCommand::Disconnect);
                    } else {
                        self.queue(UiCommand::Connect);
                    }
                }
                TrayEvent::Menu(id) if id == "quit" => {
                    self.force_quit = true;
                    self.queue(UiCommand::Shutdown);
                    self.flush_commands();
                    app.quit();
                    return;
                }
                _ => {}
            }
        }

        self.flush_commands();
        let lang = self.state.resolved_lang();
        let s = i18n::strings(lang);
        let tray_key = format!("{lang:?}|{}", s.connection_label(&self.state.connection));
        if let Some(tray) = &self.tray
            && self.last_tray_key != tray_key
        {
            self.last_tray_key = tray_key;
            tray.set_menu(&self.build_tray_menu());
            tray.set_tooltip(&s.tray_tooltip(&self.state.connection));
        }

        if app.windows().is_empty() && self.controller.is_some() {
            if self.state.connection.is_connected() || self.state.connection.is_busy() {
                self.queue(UiCommand::Shutdown);
                self.flush_commands();
            }
            app.quit();
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        // CPUI 0.5.0 calls `ui()` (not `update()`) when `close_requested` returns false.
        if self.hide_main_requested {
            self.hide_main_requested = false;
            ui.hide_window();
            return;
        }

        // Apply user-selected language / locale when changed.
        let desired_lang = self.state.resolved_lang();
        if self.applied_lang != Some(desired_lang) {
            self.applied_lang = Some(desired_lang);
            ui.set_locale(i18n::cpui_locale(desired_lang));
        }
        let s = i18n::strings(desired_lang);

        // Apply user-selected theme appearance when changed.
        let desired_theme = self.state.theme_mode();
        if self.applied_theme != Some(desired_theme) {
            self.applied_theme = Some(desired_theme);
            let appearance = match desired_theme {
                ThemeMode::System => Appearance::System,
                ThemeMode::Dark => Appearance::Dark,
                ThemeMode::Light => Appearance::Light,
            };
            ui.set_appearance(appearance);
            if desired_theme == ThemeMode::Dark {
                ui.set_theme(Theme::dark());
            } else if desired_theme == ThemeMode::Light {
                ui.set_theme(Theme::light());
            }
        }

        // Emit queued toast messages once.
        let toasts: Vec<_> = self.state.toast_queue.drain(..).collect();
        for (msg, is_err) in toasts {
            if is_err {
                ui.toast(msg).danger();
            } else {
                ui.toast(msg).success();
            }
        }

        // Sync incoming iperf3 approval dialog open/close state.
        let want_dialog = self.state.incoming_prompt.is_some();
        if want_dialog && !self.last_dialog_open {
            ui.open_dialog(IPERF3_DIALOG_KEY);
        } else if !want_dialog && self.last_dialog_open {
            ui.close_dialog(IPERF3_DIALOG_KEY);
        }
        self.last_dialog_open = want_dialog;

        let status_rgb = match &self.state.connection {
            ConnectionState::Connected { .. } => STATUS_CONNECTED,
            ConnectionState::Connecting { .. } | ConnectionState::Disconnecting { .. } => {
                STATUS_CONNECTING
            }
            ConnectionState::Error { .. } => STATUS_ERROR,
            ConnectionState::Disconnected => STATUS_DISCONNECTED,
        };

        let bg_sidebar = ui.theme().surface;
        let border_color = ui.theme().border;
        let fg_muted = ui.theme().muted_foreground;
        let peers_online = self.state.online_peer_count();

        ui.row().fill().children(|ui| {
            // Left navigation sidebar
            ui.column()
                .w(212)
                .h_fill()
                .bg(bg_sidebar)
                .border_r(1, border_color)
                .px(12)
                .py(18)
                .gap(6)
                .children(|ui| {
                    // Brand header
                    ui.row().px(8).py(6).gap(10).items_center().children(|ui| {
                        ui.canvas(Sizing::Fixed(24.0), Sizing::Fixed(24.0)).paint(|p| {
                            p.circle((12.0, 12.0), 10.0, 2.0, rgb((56, 189, 248)));
                            p.circle((12.0, 12.0), 4.0, 4.0, rgb((129, 140, 248)));
                        });
                        ui.column().gap(1).children(|ui| {
                            ui.heading("MeshLink");
                            ui.text(s.app_subtitle).text_sm().muted();
                        });
                    });

                    ui.separator();

                    ui.sidebar_label(s.menu_heading);
                    ui.sidebar_item(&mut self.state.page, Page::Home, s.nav_home)
                        .icon(IconName::Home);

                    let nodes_item = ui
                        .sidebar_item(&mut self.state.page, Page::Nodes, s.nav_nodes)
                        .icon(IconName::Server);
                    if peers_online > 0 {
                        nodes_item.badge(peers_online);
                    } else {
                        let _ = nodes_item.response();
                    }

                    ui.sidebar_item(&mut self.state.page, Page::SpeedTest, s.nav_speedtest)
                        .icon(IconName::Zap);
                    ui.sidebar_item(&mut self.state.page, Page::Profiles, s.nav_profiles)
                        .icon(IconName::Globe);
                    ui.sidebar_item(&mut self.state.page, Page::Settings, s.nav_settings)
                        .icon(IconName::Settings);

                    ui.spacer();

                    // Bottom connection indicator card
                    ui.card().p(10).gap(6).children(|ui| {
                        ui.row().gap(8).items_center().children(|ui| {
                            ui.canvas(Sizing::Fixed(10.0), Sizing::Fixed(10.0)).paint(move |p| {
                                p.circle((5.0, 5.0), 3.0, 3.0, rgb(status_rgb));
                            });
                            ui.text(s.connection_label(&self.state.connection))
                                .text_sm()
                                .font_weight(cpui::FontWeight::BOLD);
                        });
                        ui.text(self.state.active_engine().display_name())
                            .text_sm()
                            .text_color(fg_muted);
                        if let Some(ip) = self.state.local_virtual_ip {
                            ui.text(ip).text_sm().mono().muted();
                        }
                    });
                });

            // Main content area
            ui.scroll().fill().children(|ui| {
                ui.column().w_fill().p(28).gap(20).children(|ui| match self.state.page {
                    Page::Home => home::render(ui, &mut self.state, &mut self.pending_cmds),
                    Page::Nodes => nodes::render(ui, &mut self.state, &mut self.pending_cmds),
                    Page::SpeedTest => {
                        speedtest::render(ui, &mut self.state, &mut self.pending_cmds)
                    }
                    Page::Profiles => profiles::render(ui, &mut self.state, &mut self.pending_cmds),
                    Page::Settings => settings::render(ui, &mut self.state, &mut self.pending_cmds),
                });
            });
        });

        // Incoming iperf3 approval modal dialog
        if let Some(prompt) = self.state.incoming_prompt.clone() {
            let mut decision: Option<bool> = None;
            ui.dialog(IPERF3_DIALOG_KEY).w(420).children(|ui| {
                ui.heading(s.iperf_dialog_title);
                ui.text(s.iperf_request_desc(
                    &prompt.request.requester_nickname,
                    &prompt.request.requester_ip.to_string(),
                ))
                .muted();
                ui.separator();
                ui.description_list().children(|list| {
                    list.item(s.iperf_field_protocol)
                        .text(prompt.request.protocol.label());
                    list.item(s.iperf_field_direction)
                        .text(s.direction_label(prompt.request.direction));
                    list.item(s.iperf_field_duration)
                        .text(s.seconds_label(prompt.request.duration_secs));
                    list.item(s.iperf_field_streams)
                        .text(prompt.request.parallel_streams);
                });
                ui.row().gap(10).children(|ui| {
                    ui.spacer();
                    if ui.button(s.btn_decline).outline().clicked() {
                        decision = Some(false);
                    }
                    if ui.button(s.btn_accept).primary().icon(IconName::Check).clicked() {
                        decision = Some(true);
                    }
                });
            });
            if let Some(accept) = decision {
                self.pending_cmds.push(UiCommand::RespondIperf3 {
                    test_id: prompt.request.test_id,
                    accept,
                    reason: (!accept).then(|| "declined by user".to_string()),
                });
            }
        }

        // Flush any interactions immediately in the same frame cycle.
        self.flush_commands();
    }
}

/// Ensures `SingleInstance` is acquired cleanly on desktop launch.
pub fn acquire_single_instance() -> Option<SingleInstance> {
    match SingleInstance::acquire("io.meshlink.client") {
        Ok(Acquired::Held(inst)) => Some(inst),
        Ok(Acquired::Forwarded) => None,
        Err(err) => {
            log::warn!("SingleInstance unavailable: {err}");
            None
        }
    }
}
