use crate::controller::UiCommand;
use crate::i18n::Strings;
use crate::state::{AppState, SettingsPage};
use cpui::{CursorIcon, IconName, Scrollbar, Ui};
use meshlink_core::{Language, QuickCheckPolicy, ThemeMode};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    let page = state.settings_page;
    let window_blur = window_blurred(ui);
    match page {
        SettingsPage::General => render_general(ui, state, cmds, s, window_blur),
        SettingsPage::Network => render_network(ui, state, cmds, s, window_blur),
        SettingsPage::Logs => render_logs(ui, state, s),
    }
}

fn window_blurred(ui: &mut Ui<'_>) -> bool {
    let focused = ui.window_focused();
    ui.local_mut(
        "settings-window-focus",
        || focused,
        |was| {
            let lost = *was && !focused;
            *was = focused;
            lost
        },
    )
}

fn save(cmds: &mut Vec<UiCommand>) {
    if !matches!(cmds.last(), Some(UiCommand::SavePreferences)) {
        cmds.push(UiCommand::SavePreferences);
    }
}

fn back_button(ui: &mut Ui<'_>, state: &mut AppState, s: &'static Strings) {
    if ui
        .button(s.tr("返回", "Back"))
        .ghost()
        .small()
        .icon(IconName::ArrowLeft)
        .clicked()
        || super::dialogs::back_pressed(ui)
    {
        state.settings_page = SettingsPage::General;
    }
}

fn setting_row(
    ui: &mut Ui<'_>,
    label: &'static str,
    note: Option<&'static str>,
    control: impl FnOnce(&mut Ui<'_>),
) {
    ui.row()
        .w_fill()
        .items_center()
        .gap(16)
        .px(10)
        .py(9)
        .children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(label).font_medium();
                if let Some(note) = note {
                    ui.text(note).text_sm().muted();
                }
            });
            control(ui);
        });
}

fn switch_row(
    ui: &mut Ui<'_>,
    label: &'static str,
    note: Option<&'static str>,
    value: &mut bool,
) -> bool {
    let mut changed = false;
    setting_row(ui, label, note, |ui| {
        changed = ui
            .switch(value, "")
            .small()
            .min_w(48)
            .min_h(28)
            .aria_label(label)
            .changed();
    });
    changed
}

fn nav_row(ui: &mut Ui<'_>, label: &'static str) -> bool {
    let t = ui.theme();
    let (open, row) = ui
        .row()
        .w_fill()
        .h(42)
        .px(10)
        .gap(12)
        .items_center()
        .rounded(6)
        .hover(move |s| s.bg(t.muted))
        .children_with_response(|ui| {
            ui.text(label).font_medium().w_fill();
            ui.button(label)
                .ghost()
                .small()
                .icon(IconName::ChevronRight)
                .icon_only()
                .tooltip(label)
                .clicked()
        });
    if row.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    open || row.clicked()
}

fn render_general(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    s: &'static Strings,
    window_blur: bool,
) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.title(s.nav_settings);
    });

    ui.card().w_fill().p(8).gap(0).children(|ui| {
        nickname_row(ui, state, cmds, s, window_blur);
        ui.separator();
        language_row(ui, state, cmds, s);
        ui.separator();
        appearance_row(ui, state, cmds, s);
        ui.separator();
        if switch_row(
            ui,
            s.switch_minimize_tray,
            None,
            &mut state.config.preferences.minimize_to_tray,
        ) {
            state.config.preferences.close_behavior_chosen = true;
            save(cmds);
        }
    });

    ui.card().w_fill().p(8).gap(0).children(|ui| {
        if nav_row(ui, s.tr("高级网络设置", "Advanced Network")) {
            state.settings_page = SettingsPage::Network;
        }
        ui.separator();
        if nav_row(ui, s.diag_log_title) {
            state.settings_page = SettingsPage::Logs;
        }
    });
}

fn nickname_row(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    s: &'static Strings,
    window_blur: bool,
) {
    setting_row(ui, s.field_nickname, None, |ui| {
        let response = ui
            .text_input(&mut state.config.preferences.nickname)
            .placeholder(s.placeholder_nickname)
            .aria_label(s.field_nickname)
            .max_length(48)
            .small()
            .w(230)
            .response();
        state.preferences_dirty |= response.changed();
        if state.preferences_dirty && (response.submitted() || response.lost_focus() || window_blur)
        {
            save(cmds);
        }
    });
}

fn language_row(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    s: &'static Strings,
) {
    setting_row(ui, s.field_language, None, |ui| {
        let mut lang = state.config.preferences.language;
        let changed = ui
            .segmented(&mut lang)
            .small()
            .aria_label(s.field_language)
            .children(|seg| {
                seg.item(Language::Auto, s.lang_auto);
                seg.item(Language::En, s.lang_en);
                seg.item(Language::ZhCn, s.lang_zh_cn);
            });
        state.config.preferences.language = lang;
        if changed {
            save(cmds);
        }
    });
}

fn appearance_row(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    s: &'static Strings,
) {
    setting_row(ui, s.field_appearance, None, |ui| {
        let mut theme = state.config.preferences.theme;
        let changed = ui
            .segmented(&mut theme)
            .small()
            .aria_label(s.field_appearance)
            .children(|seg| {
                seg.item(ThemeMode::System, s.theme_system);
                seg.item(ThemeMode::Dark, s.theme_dark);
                seg.item(ThemeMode::Light, s.theme_light);
            });
        state.config.preferences.theme = theme;
        if changed {
            save(cmds);
        }
    });
}

fn render_network(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    s: &'static Strings,
    window_blur: bool,
) {
    let reconnect_note = s.tr("重新连接后生效", "Applies after reconnecting");
    let rpc_changed = state
        .session
        .as_ref()
        .is_some_and(|session| session.rpc_port != state.config.preferences.rpc_port);
    let broadcast_changed = state
        .session
        .as_ref()
        .is_some_and(|session| session.broadcast != state.config.preferences.lan_broadcast_forward);

    ui.row().w_fill().items_center().gap(10).children(|ui| {
        back_button(ui, state, s);
        ui.title(s.tr("高级网络设置", "Advanced Network"));
    });

    ui.card().w_fill().p(8).gap(0).children(|ui| {
        if switch_row(
            ui,
            s.switch_lan_broadcast,
            broadcast_changed.then_some(reconnect_note),
            &mut state.config.preferences.lan_broadcast_forward,
        ) {
            save(cmds);
        }
        ui.separator();
        rpc_port_row(
            ui,
            state,
            cmds,
            s,
            window_blur,
            rpc_changed.then_some(reconnect_note),
        );
        ui.separator();
        quick_checks_row(ui, state, cmds, s);
        ui.separator();
        if switch_row(
            ui,
            s.switch_auto_apply,
            None,
            &mut state.config.preferences.auto_apply_hosted_updates,
        ) {
            save(cmds);
        }
    });
}

fn rpc_port_row(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    s: &'static Strings,
    window_blur: bool,
    note: Option<&'static str>,
) {
    setting_row(ui, s.field_rpc_port, note, |ui| {
        let response = ui
            .number_input(&mut state.config.preferences.rpc_port, 1024..=65535)
            .no_steppers()
            .small()
            .w(120)
            .aria_label(s.field_rpc_port)
            .response();
        state.preferences_dirty |= response.changed();
        if state.preferences_dirty && (response.submitted() || response.lost_focus() || window_blur)
        {
            save(cmds);
        }
    });
}

fn quick_checks_row(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    s: &'static Strings,
) {
    let label = s.tr("允许好友快速测试", "Allow quick checks");
    setting_row(
        ui,
        label,
        Some(s.tr(
            "无需逐次确认，单次测试数据最多 2.61 MB。",
            "No prompts. At most 2.61 MB of test data per check.",
        )),
        |ui| {
            let mut policy = state.config.preferences.quick_checks;
            let changed = ui
                .segmented(&mut policy)
                .small()
                .aria_label(label)
                .children(|seg| {
                    seg.item(
                        QuickCheckPolicy::PrivateNetworks,
                        s.tr("有共享密钥的网络", "Shared-secret networks"),
                    );
                    seg.item(
                        QuickCheckPolicy::AllNetworks,
                        s.tr("所有网络", "All networks"),
                    );
                    seg.item(QuickCheckPolicy::Off, s.tr("关闭", "Off"));
                });
            state.config.preferences.quick_checks = policy;
            if changed {
                save(cmds);
            }
        },
    );
}

fn render_logs(ui: &mut Ui<'_>, state: &mut AppState, s: &'static Strings) {
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        back_button(ui, state, s);
        ui.title(s.diag_log_title);
        ui.spacer();
        let joined = state.logs.join("\n");
        ui.copy_button(joined)
            .small()
            .aria_label(s.tr("复制日志", "Copy logs"))
            .disabled(state.logs.is_empty());
    });

    ui.card().w_fill().h_fill().p(12).gap(0).children(|ui| {
        if state.logs.is_empty() {
            ui.text(s.empty_logs).text_sm().muted();
        } else {
            let logs = &state.logs;
            ui.scroll()
                .w_fill()
                .h_fill()
                .gap(3)
                .scrollbar(Scrollbar::Auto)
                .stick_to_end()
                .children(|ui| {
                    for line in logs {
                        ui.text(line).text_sm().mono();
                    }
                });
        }
    });
}
