pub mod charts;
mod dialogs;
pub mod home;
pub mod nodes;
pub mod profiles;
pub mod settings;
pub mod speedtest;

use crate::controller::{AppController, UiCommand};
use crate::i18n::{self, ResolvedLang};
use crate::state::{AppState, Page};
use crate::theme;
use cpui::{App, AppControl, Appearance, Color, IconName, Sizing, Ui, Window};
use cpui_desktop::{Acquired, SingleInstance, Tray, TrayEvent, TrayItem, TrayMenu};
use cpui_notify::{Notification, Notifications};
use meshlink_core::{ConnectionState, ThemeMode};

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
    pub hide_main_requested: bool,
    last_tray_key: String,
    pub force_quit: bool,
    ask_close: bool,
    ask_unsaved: bool,
    quit_when_stopped: bool,
    hidden_by_tray: bool,
    remember_close: bool,
    notifications: Option<Notifications>,
    notified_request: Option<String>,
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
            hide_main_requested: false,
            last_tray_key: String::new(),
            force_quit: false,
            ask_close: false,
            ask_unsaved: false,
            quit_when_stopped: false,
            hidden_by_tray: false,
            remember_close: false,
            notifications: None,
            notified_request: None,
        }
    }

    pub fn new_headless(state: AppState) -> Self {
        Self::new(state, None, None)
    }

    pub fn queue(&mut self, cmd: UiCommand) {
        self.pending_cmds.push(cmd);
    }

    fn flush_commands(&mut self) {
        for cmd in self.pending_cmds.drain(..) {
            if let Some(ctrl) = &self.controller {
                ctrl.dispatch(&mut self.state, cmd);
                continue;
            }
            match cmd {
                UiCommand::SetPeerRelayDisallowed {
                    peer_key,
                    disallowed,
                } => {
                    if let Some(node) = self
                        .state
                        .snapshot
                        .nodes
                        .iter_mut()
                        .find(|n| !n.is_self && n.id == peer_key)
                    {
                        node.disallowed_as_relay = disallowed;
                        if disallowed {
                            self.state.disallowed_relays.insert(peer_key);
                        } else {
                            self.state.disallowed_relays.remove(&peer_key);
                        }
                    }
                }
                UiCommand::RespondIperf3 { .. } => self.state.incoming_prompt = None,
                _ => {}
            }
        }
    }

    fn save_draft(&mut self) {
        if self.state.preferences_dirty {
            self.queue(UiCommand::SavePreferences);
            self.flush_commands();
        }
    }

    fn show_main(&mut self, app: &mut AppControl<'_>) {
        self.hidden_by_tray = false;
        app.show_window(Window::MAIN);
        app.focus_window(Window::MAIN);
    }

    fn begin_quit(&mut self, discard: bool) -> bool {
        if !discard {
            self.save_draft();
            if self.state.save_failed {
                self.ask_unsaved = true;
                return false;
            }
        }
        self.force_quit = true;
        self.ask_unsaved = false;
        self.ask_close = false;
        self.state.cancel_import();
        if let Some(notifications) = &self.notifications {
            notifications.remove("speedtest");
        }
        if self.controller.is_some()
            && (self.state.connection.is_connected() || self.state.connection.is_busy())
        {
            self.quit_when_stopped = true;
            self.state.navigate(Page::Home);
            self.queue(UiCommand::Shutdown);
            self.flush_commands();
            false
        } else {
            true
        }
    }

    fn ensure_tray(&mut self, app: &mut AppControl<'_>) {
        if self.tray_tried || self.controller.is_none() {
            return;
        }
        self.tray_tried = true;
        if let Some(icon) = make_tray_icon()
            && let Ok(tray) = Tray::new("io.meshlink.client", &icon)
        {
            tray.wake_with(app.waker());
            self.tray = Some(tray);
        }
    }

    fn refresh_tray(&mut self) {
        let Some(tray) = &self.tray else {
            return;
        };
        let state = &self.state;
        let s = state.strings();
        let live = state.connection.is_connected() || state.connection.is_busy();
        let toggle = match state.connection {
            ConnectionState::Connecting { .. } | ConnectionState::Disconnecting { .. } => {
                state.connection_label()
            }
            ConnectionState::Connected { .. } => s.tray_disconnect,
            _ => s.tray_connect,
        };
        let tip = if live {
            format!(
                "{} — {}",
                state.active_profile_name(),
                state.connection_label()
            )
        } else {
            s.tray_tooltip(&state.connection)
        };
        let disabled = state.connection.is_busy()
            || state.import_task.is_some()
            || state.config.active_profile().is_none();
        let show = if state.incoming_prompt.is_some() {
            s.tr("查看测速请求", "View speed test request")
        } else {
            s.tray_show
        };
        let key = format!("{tip}|{toggle}|{disabled}|{show}");
        if key == self.last_tray_key {
            return;
        }
        self.last_tray_key = key;
        tray.set_tooltip(&tip);
        tray.set_menu(
            &TrayMenu::new()
                .item(TrayItem::new("show", show))
                .item(TrayItem::new("toggle", toggle).disabled(disabled))
                .separator()
                .item(TrayItem::new(
                    "quit",
                    if live {
                        s.tr("断开并退出", "Disconnect and quit")
                    } else {
                        s.tray_quit
                    },
                )),
        );
    }

    fn notify_request(&mut self, app: &mut AppControl<'_>) {
        if self.controller.is_none() {
            return;
        }
        let prompt = self
            .state
            .incoming_prompt
            .as_ref()
            .filter(|p| p.deadline > std::time::Instant::now());
        let id = prompt.map(|p| &p.request.test_id);
        if self.notified_request.as_ref() != id {
            if let Some(notifications) = &self.notifications {
                notifications.remove("speedtest");
            }
            self.notified_request = id.cloned();
            if let Some(p) = prompt {
                let s = self.state.strings();
                let text = s.iperf_request_desc(
                    &p.request.requester_nickname,
                    &p.request.requester_ip.to_string(),
                );
                let result = (|| {
                    if self.notifications.is_none() {
                        self.notifications = Some(Notifications::new("MeshLink", app.waker())?);
                    }
                    self.notifications.as_ref().unwrap().send(
                        "speedtest",
                        Notification::new(s.iperf_dialog_title).body(text),
                    )
                })();
                if let Err(err) = result {
                    self.state.push_log(format!("Notification: {err}"));
                    // 不抢游戏焦点；系统通知不可用时仍能在窗口和托盘看到待办。
                    if self.hidden_by_tray {
                        self.hidden_by_tray = false;
                        app.show_window(Window::MAIN);
                    }
                }
            }
        }
        if let Some(notifications) = &self.notifications
            && !notifications.clicked().is_empty()
            && self.state.incoming_prompt.is_some()
        {
            self.show_main(app);
        }
    }

    fn navigation(&mut self, ui: &mut Ui<'_>, narrow: bool) {
        let s = self.state.strings();
        let t = ui.theme();
        let mut page = self.state.page;
        ui.column()
            .w(if narrow { 156 } else { 184 })
            .h_fill()
            .bg(t.surface)
            .border_r(1, t.border)
            .px(12)
            .py(18)
            .gap(6)
            .children(|ui| {
                ui.row().h(44).px(8).gap(9).items_center().children(|ui| {
                    ui.canvas(Sizing::Fixed(24.), Sizing::Fixed(24.))
                        .paint(|p| {
                            p.circle((12., 12.), 9.5, 2., rgb((56, 189, 248)));
                            p.circle((12., 12.), 3.5, 3.8, rgb((129, 140, 248)));
                        });
                    ui.text("MeshLink").font_semibold().text_size(17);
                });
                for (to, label, icon) in [
                    (Page::Home, s.nav_home, IconName::Home),
                    (Page::Nodes, s.nav_nodes, IconName::Server),
                    (Page::SpeedTest, s.nav_speedtest, IconName::Zap),
                    (Page::Profiles, s.nav_profiles, IconName::Globe),
                    (Page::Settings, s.nav_settings, IconName::Settings),
                ] {
                    if to == Page::Settings {
                        ui.spacer();
                    }
                    if ui
                        .sidebar_item(&mut page, to, label)
                        .icon(icon)
                        .response()
                        .clicked()
                    {
                        self.save_draft();
                        self.state.navigate(to);
                    }
                }
                if page != Page::Home
                    && (self.state.connection.is_connected() || self.state.connection.is_busy())
                {
                    ui.column()
                        .w_fill()
                        .border_t(1, t.border)
                        .pt(10)
                        .px(6)
                        .gap(4)
                        .children(|ui| {
                            ui.text(self.state.active_profile_name())
                                .w_fill()
                                .truncate()
                                .font_semibold()
                                .text_size(13)
                                .tooltip(self.state.active_profile_name());
                            if let Some(ip) =
                                self.state.local_virtual_ip.filter(|_| self.state.ready())
                            {
                                ui.row().w_fill().gap(1).items_center().children(|ui| {
                                    ui.text(ip).mono().text_size(12).muted();
                                    ui.copy_button(ip)
                                        .small()
                                        .aria_label(s.tr("复制本机 IP", "Copy your IP"));
                                });
                            } else {
                                ui.text(self.state.connection_label()).text_sm().muted();
                            }
                        });
                }
            });
        if page != self.state.page {
            self.save_draft();
            self.state.navigate(page);
        }
    }
}

fn make_tray_icon() -> Option<cpui::Bitmap> {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let dist = (x as f32 - 15.5).hypot(y as f32 - 15.5);
            let idx = (y * size + x) * 4;
            if dist <= 13.0 {
                rgba[idx..idx + 4].copy_from_slice(&[15, 23, 42, 255]);
            }
            if dist <= 6.0 {
                rgba[idx..idx + 4].copy_from_slice(&[56, 189, 248, 255]);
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
        if window != Window::MAIN {
            return true;
        }
        if self.quit_when_stopped {
            return false;
        }
        if self.force_quit {
            return true;
        }
        self.save_draft();
        let pref = &self.state.config.preferences;
        if should_minimize_to_tray(
            window,
            false,
            pref.minimize_to_tray,
            self.tray.is_some(),
            &self.state.connection,
        ) {
            self.hide_main_requested = true;
            return false;
        }
        if self.tray.is_some()
            && !pref.close_behavior_chosen
            && (self.state.connection.is_connected() || self.state.connection.is_busy())
        {
            self.ask_close = true;
            return false;
        }
        self.begin_quit(false)
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if std::mem::take(&mut self.hide_main_requested) {
            self.hidden_by_tray = true;
            app.hide_window(Window::MAIN);
        }
        if let Some(ctrl) = &self.controller {
            ctrl.set_waker(app.waker());
            ctrl.drain_updates(&mut self.state);
        }
        if self.quit_when_stopped {
            if !(self.state.connection.is_connected() || self.state.connection.is_busy()) {
                app.quit();
            }
            return;
        }
        if let Some(inst) = &self.single_instance {
            inst.wake_with(app.waker());
            if inst.activations().count() > 0 {
                self.show_main(app);
            }
        }
        self.ensure_tray(app);
        self.notify_request(app);
        let tray_events: Vec<_> = self.tray.iter().flat_map(Tray::events).collect();
        for ev in tray_events {
            match ev {
                TrayEvent::Clicked => {
                    self.show_main(app);
                }
                TrayEvent::Menu(id) if id == "show" => {
                    self.show_main(app);
                }
                TrayEvent::Menu(id) if id == "toggle" && !self.state.connection.is_busy() => {
                    self.queue(if self.state.connection.is_connected() {
                        UiCommand::Disconnect
                    } else {
                        UiCommand::Connect
                    });
                }
                TrayEvent::Menu(id) if id == "quit" => {
                    if self.begin_quit(false) {
                        app.quit();
                        return;
                    }
                    if self.ask_unsaved {
                        self.show_main(app);
                    }
                }
                _ => {}
            }
        }
        self.flush_commands();
        self.refresh_tray();
        if app.windows().is_empty() && self.controller.is_some() {
            app.quit();
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        if std::mem::take(&mut self.hide_main_requested) {
            self.hidden_by_tray = true;
            ui.hide_window();
            return;
        }
        let lang = self.state.resolved_lang();
        if self.applied_lang != Some(lang) {
            self.applied_lang = Some(lang);
            ui.set_locale(i18n::cpui_locale(lang));
        }
        let theme = self.state.theme_mode();
        if self.applied_theme != Some(theme) {
            if self.applied_theme.is_none() {
                ui.set_themes(theme::desktop_theme(false), theme::desktop_theme(true));
            }
            self.applied_theme = Some(theme);
            ui.set_appearance(match theme {
                ThemeMode::System => Appearance::System,
                ThemeMode::Light => Appearance::Light,
                ThemeMode::Dark => Appearance::Dark,
            });
        }
        let s = self.state.strings();
        for (msg, is_err) in self.state.toast_queue.drain(..) {
            if is_err {
                ui.toast(msg).danger();
            } else {
                ui.toast(msg).success();
            }
        }
        let danger = ui.theme().danger;
        let (w, h) = ui.window_size();
        let narrow = w < 980.;
        let pad = if narrow || h < 650. { 22 } else { 28 };
        let settings_page = self.state.settings_page;
        ui.row().fill().gap(0).children(|ui| {
            self.navigation(ui, narrow);
            ui.column().fill().min_w(0).p(pad).gap(16).children(|ui| {
                if self.state.save_failed {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text(s.tr(
                            "更改尚未保存到磁盘。",
                            "Changes have not been saved to disk.",
                        ))
                        .text_color(danger)
                        .w_fill();
                        if ui
                            .button(s.tr("重新保存", "Try saving again"))
                            .outline()
                            .clicked()
                        {
                            self.queue(UiCommand::SavePreferences);
                        }
                    });
                }
                let state = &mut self.state;
                let cmds = &mut self.pending_cmds;
                match state.page {
                    Page::Home => home::render(ui, state, cmds),
                    Page::Nodes => nodes::render(ui, state, cmds),
                    Page::SpeedTest => speedtest::render(ui, state, cmds),
                    Page::Profiles => profiles::render(ui, state, cmds),
                    Page::Settings => settings::render(ui, state, cmds),
                }
            });
        });
        if self.state.settings_page != settings_page {
            self.save_draft();
        }
        self.dialogs(ui);
        if !self.pending_cmds.is_empty() {
            self.flush_commands();
            ui.request_repaint();
        }
    }
}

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
