use crate::controller::UiCommand;
use crate::state::AppState;
use cpui::{IconName, Ui};
use meshlink_core::{Language, ThemeMode};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    ui.column().gap(2).children(|ui| {
        ui.title(s.nav_settings);
        ui.text(s.settings_subtitle).muted();
    });

    ui.card().w_fill().p(20).gap(14).children(|ui| {
        ui.heading(s.settings_general);
        ui.field(s.field_nickname)
            .description(s.desc_nickname)
            .children(|ui| {
                ui.text_input(&mut state.config.preferences.nickname)
                    .placeholder(s.placeholder_nickname)
                    .response()
            });

        ui.field(s.field_language).children(|ui| {
            let mut lang = state.config.preferences.language;
            let _ = ui.segmented(&mut lang).children(|seg| {
                seg.item(Language::Auto, s.lang_auto);
                seg.item(Language::En, s.lang_en);
                seg.item(Language::ZhCn, s.lang_zh_cn);
            });
            state.config.preferences.language = lang;
            ui.text("").text_sm().response()
        });

        ui.field(s.field_appearance).children(|ui| {
            let mut theme = state.config.preferences.theme;
            let _ = ui.segmented(&mut theme).children(|seg| {
                seg.item(ThemeMode::System, s.theme_system);
                seg.item(ThemeMode::Dark, s.theme_dark);
                seg.item(ThemeMode::Light, s.theme_light);
            });
            state.config.preferences.theme = theme;
            ui.text("").text_sm().response()
        });

        ui.separator();

        ui.column().gap(2).w_fill().children(|ui| {
            ui.switch(
                &mut state.config.preferences.minimize_to_tray,
                s.switch_minimize_tray,
            )
            .label_left()
            .w_fill();
            ui.text(s.desc_minimize_tray).text_sm().muted();
        });

        ui.switch(
            &mut state.config.preferences.lan_broadcast_forward,
            s.switch_lan_broadcast,
        )
        .label_left()
        .w_fill();

        ui.switch(
            &mut state.config.preferences.auto_apply_hosted_updates,
            s.switch_auto_apply,
        )
        .label_left()
        .w_fill();

        ui.field(s.field_rpc_port)
            .description(s.desc_rpc_port)
            .children(|ui| {
                ui.number_input(&mut state.config.preferences.rpc_port, 1024..=65535)
                    .w(140)
                    .response()
            });

        ui.row().w_fill().children(|ui| {
            ui.spacer();
            if ui
                .button(s.btn_save_settings)
                .primary()
                .icon(IconName::Check)
                .clicked()
            {
                cmds.push(UiCommand::SavePreferences);
            }
        });
    });

    ui.card().w_fill().p(20).gap(12).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.row().gap(8).items_center().children(|ui| {
                ui.icon(IconName::Terminal).size(16);
                ui.heading(s.diag_log_title);
            });
            ui.spacer();
            let joined = state.logs.join("\n");
            ui.copy_button(joined).small();
        });

        if state.logs.is_empty() {
            ui.text(s.empty_logs).text_sm().muted();
        } else {
            let logs = state.logs.clone();
            ui.list(logs.len())
                .row_height(22)
                .h(220)
                .show(|ui, row| {
                    ui.text(&logs[row]).text_sm().mono();
                });
        }
    });
}
