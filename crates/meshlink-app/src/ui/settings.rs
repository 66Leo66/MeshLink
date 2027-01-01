use crate::controller::UiCommand;
use crate::state::AppState;
use cpui::{IconName, Ui};
use meshlink_core::ThemeMode;

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    ui.column().gap(2).children(|ui| {
        ui.title("Settings");
        ui.text("Personalize MeshLink and inspect engine diagnostic logs.")
            .muted();
    });

    ui.card().w_fill().p(20).gap(14).children(|ui| {
        ui.heading("General");
        ui.field("Display Nickname")
            .description("Shown to friends on the Nodes page and in speed test requests.")
            .children(|ui| {
                ui.text_input(&mut state.config.preferences.nickname)
                    .placeholder("Player")
                    .response()
            });

        ui.field("Appearance").children(|ui| {
            let mut theme = state.config.preferences.theme;
            let _ = ui.segmented(&mut theme).children(|seg| {
                seg.item(ThemeMode::System, "System");
                seg.item(ThemeMode::Dark, "Dark");
                seg.item(ThemeMode::Light, "Light");
            });
            state.config.preferences.theme = theme;
            ui.text("").text_sm().response()
        });

        ui.separator();

        ui.switch(
            &mut state.config.preferences.minimize_to_tray,
            "Minimize to system tray on close",
        )
        .label_left()
        .w_fill();

        ui.switch(
            &mut state.config.preferences.lan_broadcast_forward,
            "Forward LAN game broadcasts (WinIPBroadcast-style)",
        )
        .label_left()
        .w_fill();

        ui.switch(
            &mut state.config.preferences.auto_apply_hosted_updates,
            "Auto-apply hosted configuration updates",
        )
        .label_left()
        .w_fill();

        ui.field("MeshLink RPC Port")
            .description("TCP port bound on the virtual mesh IP for telemetry & iperf3 prompts.")
            .children(|ui| {
                ui.number_input(&mut state.config.preferences.rpc_port, 1024..=65535)
                    .w(140)
                    .response()
            });

        ui.row().w_fill().children(|ui| {
            ui.spacer();
            if ui
                .button("Save Settings")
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
                ui.heading("Diagnostics Log");
            });
            ui.spacer();
            let joined = state.logs.join("\n");
            ui.copy_button(joined).small();
        });

        if state.logs.is_empty() {
            ui.text("No log entries yet.").text_sm().muted();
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
