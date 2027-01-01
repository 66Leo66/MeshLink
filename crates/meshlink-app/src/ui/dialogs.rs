use super::MeshLinkApp;
use crate::controller::UiCommand;
use cpui::Ui;
use std::time::{Duration, Instant};

const CLOSE: &str = "close_session";
const UNSAVED: &str = "unsaved_changes";
const REQUEST: &str = "incoming_iperf3_prompt";

pub(super) fn back_pressed(ui: &Ui<'_>) -> bool {
    ![CLOSE, UNSAVED, REQUEST]
        .into_iter()
        .any(|key| ui.is_dialog_open(key))
        && ui.key_pressed(cpui::Key::Escape)
}

impl MeshLinkApp {
    pub(super) fn dialogs(&mut self, ui: &mut Ui<'_>) {
        if self.ask_close
            && !(self.state.connection.is_connected() || self.state.connection.is_busy())
        {
            self.ask_close = false;
            ui.close_dialog(CLOSE);
            ui.request_close();
        }
        // 关闭窗口的询问优先，避免两个弹窗争夺键盘焦点。
        if self.ask_unsaved {
            ui.close_dialog(REQUEST);
            ui.close_dialog(CLOSE);
            self.unsaved_dialog(ui);
        } else if self.ask_close {
            ui.close_dialog(REQUEST);
            self.close_dialog(ui);
        } else if self.state.incoming_prompt.is_some() {
            self.approval(ui);
        } else if ui.is_dialog_open(REQUEST) {
            ui.close_dialog(REQUEST);
        }
    }

    fn close_dialog(&mut self, ui: &mut Ui<'_>) {
        let s = self.state.strings();
        if !ui.is_dialog_open(CLOSE) {
            ui.open_dialog(CLOSE);
        }
        let mut hide = false;
        let mut quit = false;
        let mut cancel = false;
        ui.dialog(CLOSE)
            .w(478)
            .title(s.tr("关闭 MeshLink？", "Close MeshLink?"))
            .children(|ui| {
                let name = self.state.active_profile_name();
                ui.text(if s.is_zh {
                    format!("退出会断开「{name}」，正在进行的联机游戏可能中断。")
                } else {
                    format!("Quitting disconnects {name} and may interrupt your game.")
                });
                ui.checkbox(
                    &mut self.remember_close,
                    s.tr("记住我的选择", "Remember my choice"),
                );
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    cancel = ui.button(s.tr("取消", "Cancel")).ghost().clicked();
                    ui.spacer();
                    quit = ui
                        .button(s.tr("断开并退出", "Disconnect and quit"))
                        .outline()
                        .clicked();
                    hide = ui
                        .button(s.tr("在后台继续运行", "Keep running"))
                        .primary()
                        .clicked();
                });
            });
        if cancel || quit || hide || ui.dialog_dismissed(CLOSE) {
            self.ask_close = false;
            ui.close_dialog(CLOSE);
            if std::mem::take(&mut self.remember_close) && (hide || quit) {
                self.state.config.preferences.minimize_to_tray = hide;
                self.state.config.preferences.close_behavior_chosen = true;
                self.queue(UiCommand::SavePreferences);
            }
            self.flush_commands();
            if hide {
                self.hidden_by_tray = true;
                ui.hide_window();
            }
            if quit && self.begin_quit(false) {
                ui.close_window();
            }
        }
    }

    fn unsaved_dialog(&mut self, ui: &mut Ui<'_>) {
        let s = self.state.strings();
        if !ui.is_dialog_open(UNSAVED) {
            ui.open_dialog(UNSAVED);
        }
        let (mut cancel, mut discard, mut retry) = (false, false, false);
        ui.dialog(UNSAVED).w(494).title(s.tr("更改尚未保存", "Changes not saved")).children(|ui| {
            ui.text(s.tr("无法写入配置文件。可以重试，也可以放弃未保存的更改并退出。", "MeshLink could not write its configuration. Retry, or quit without saving the changes."));
            ui.row().w_fill().gap(8).children(|ui| {
                cancel=ui.button(s.tr("取消", "Cancel")).ghost().clicked();
                ui.spacer();
                discard=ui.button(s.tr("不保存并退出", "Quit without saving")).outline().clicked();
                retry=ui.button(s.tr("重试保存并退出", "Save and quit")).primary().clicked();
            });
        });
        if retry {
            self.queue(UiCommand::SavePreferences);
            self.flush_commands();
            if self.state.save_failed {
                ui.toast(s.tr("仍无法保存配置。", "Still unable to save configuration."))
                    .danger();
                return;
            }
        }
        if cancel || discard || retry || ui.dialog_dismissed(UNSAVED) {
            self.ask_unsaved = false;
            ui.close_dialog(UNSAVED);
            if (retry || discard) && self.begin_quit(discard) {
                ui.close_window();
            }
        }
    }

    fn approval(&mut self, ui: &mut Ui<'_>) {
        let Some(prompt) = &self.state.incoming_prompt else {
            return;
        };
        let s = self.state.strings();
        let request = &prompt.request;
        let remaining = prompt.deadline.saturating_duration_since(Instant::now());
        let seconds = remaining.as_secs_f64().ceil() as u32;
        if seconds == 0 {
            ui.close_dialog(REQUEST);
            self.state.incoming_prompt = None;
            return;
        }
        ui.request_repaint_after(remaining.min(Duration::from_secs(1)));
        if !ui.is_dialog_open(REQUEST) {
            ui.open_dialog(REQUEST);
        }
        let mut decision = None;
        ui.dialog(REQUEST)
            .title(s.iperf_dialog_title)
            .w(420)
            .children(|ui| {
                ui.text(s.iperf_request_desc(
                    &request.requester_nickname,
                    &request.requester_ip.to_string(),
                ));
                ui.description_list().children(|list| {
                    list.item(s.iperf_field_protocol)
                        .text(request.protocol.label());
                    list.item(s.tr("对方的测速方向", "Peer’s direction"))
                        .text(s.direction_label(request.direction));
                    list.item(s.iperf_field_duration)
                        .text(s.seconds_label(request.duration_secs));
                    if request.parallel_streams > 1 {
                        list.item(s.iperf_field_streams)
                            .text(request.parallel_streams);
                    }
                    if let Some(rate) = request.udp_bitrate_bps {
                        list.item(s.tr("目标速率", "Target rate"))
                            .text(format!("{} Mbps", rate / 1_000_000));
                    }
                });
                ui.text(if s.is_zh {
                    format!("测速可能影响游戏。{seconds} 秒后自动拒绝。")
                } else {
                    format!("Testing may affect gameplay. Auto-declines in {seconds} s.")
                })
                .text_sm()
                .muted();
                ui.row().w_fill().gap(10).children(|ui| {
                    ui.spacer();
                    let decline = ui.button(s.btn_decline).outline().response();
                    ui.focus_on_open(&decline);
                    if decline.clicked() {
                        decision = Some(false);
                    }
                    if ui
                        .button(s.tr("允许本次测速", "Allow once"))
                        .primary()
                        .clicked()
                    {
                        decision = Some(true);
                    }
                });
            });
        if ui.dialog_dismissed(REQUEST) {
            decision = Some(false);
        }
        if let Some(accept) = decision {
            ui.close_dialog(REQUEST);
            self.pending_cmds.push(UiCommand::RespondIperf3 {
                test_id: request.test_id.clone(),
                accept,
                reason: (!accept).then(|| "declined by user".into()),
            });
        }
    }
}
