mod transport;

use self::transport::transport;
use crate::controller::UiCommand;
use crate::i18n::Strings;
use crate::state::{AppState, Page, ProfilePage};
use cpui::{IconName, Ui};
use meshlink_core::{EngineKind, HostedSyncStatus, InviteLink, MeshProfile};
use std::time::Duration;

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    match state.profile_page.clone() {
        ProfilePage::List => networks(ui, state, cmds),
        ProfilePage::Import => invite(ui, state, cmds, false),
        ProfilePage::Create => create(ui, state, cmds),
        ProfilePage::Details(id) => details(ui, state, cmds, &id),
        ProfilePage::Transport(id) => transport(ui, state, cmds, &id),
    }
}

fn back(ui: &mut Ui<'_>, state: &mut AppState) {
    let s = state.strings();
    if ui
        .button(s.nav_profiles)
        .ghost()
        .icon(IconName::ArrowLeft)
        .clicked()
        || super::dialogs::back_pressed(ui)
    {
        state.navigate(Page::Profiles);
    }
}

pub fn invite(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>, connect: bool) {
    let s = state.strings();
    let danger = ui.theme().danger;
    if !connect {
        back(ui, state);
    } else if !state.config.profiles.is_empty()
        && (ui
            .button(s.tr("已保存的网络", "Saved networks"))
            .ghost()
            .icon(IconName::ArrowLeft)
            .clicked()
            || super::dialogs::back_pressed(ui))
    {
        state.navigate(Page::Home);
    }
    ui.column()
        .fill()
        .items_center()
        .justify_center()
        .children(|ui| {
            ui.column().w(528).gap(16).children(|ui| {
                ui.title(if connect {
                    s.tr("加入好友的网络", "Join a friend’s network")
                } else {
                    s.tr("导入网络", "Import network")
                });
                ui.text(if connect {
                    s.tr(
                        "粘贴好友发来的邀请链接或托管配置地址。",
                        "Paste an invite link or a hosted configuration URL.",
                    )
                } else {
                    s.tr(
                        "保存到网络列表，不会中断当前连接。",
                        "Save the network without switching connections.",
                    )
                })
                .muted();
                let form = &mut state.profile_form;
                ui.row().w_fill().gap(10).items_center().children(|ui| {
                    let edit = ui
                        .text_input(&mut form.invite_input)
                        .placeholder(s.tr("meshlink:// 或 https://", "meshlink:// or https://"))
                        .aria_label(s.tr("邀请链接或配置地址", "Invitation or configuration URL"))
                        .autofocus()
                        .clearable()
                        .disabled(state.import_task.is_some())
                        .response();
                    if edit.changed() {
                        form.error = None;
                    }
                    let raw = form.invite_input.trim();
                    if raw.is_empty() && state.import_task.is_none() {
                        if ui
                            .button(s.tr("粘贴", "Paste"))
                            .primary()
                            .icon(IconName::Clipboard)
                            .clicked()
                        {
                            if let Some(text) = ui.clipboard_text().filter(|v| !v.trim().is_empty())
                            {
                                form.invite_input = text.trim().to_string();
                                form.error = None;
                            } else {
                                form.error = Some(
                                    s.tr("剪贴板中没有文字。", "No text in the clipboard.")
                                        .into(),
                                );
                            }
                            ui.focus(&edit);
                        }
                    } else {
                        let label = if state.import_task.is_some() {
                            s.tr("正在下载…", "Downloading…")
                        } else if form.error.is_some() {
                            s.tr("重试", "Retry")
                        } else if connect {
                            s.btn_connect
                        } else {
                            s.btn_import
                        };
                        let submit = ui
                            .button(label)
                            .primary()
                            .loading(state.import_task.is_some())
                            .disabled(state.import_task.is_some() || state.connection.is_busy())
                            .clicked();
                        if (submit || edit.submitted())
                            && state.import_task.is_none()
                            && !state.connection.is_busy()
                        {
                            cmds.push(UiCommand::ImportInvite {
                                raw: raw.into(),
                                connect,
                            });
                        }
                    }
                });
                if state.import_task.is_some()
                    && ui
                        .button(s.tr("取消下载", "Cancel download"))
                        .ghost()
                        .clicked()
                {
                    if let Some(task) = state.import_task.take() {
                        task.cancel();
                    }
                }
                if let Some(message) = &form.error {
                    ui.text(message).text_color(danger);
                } else if connect
                    && !form.invite_input.trim().is_empty()
                    && state.import_task.is_none()
                {
                    ui.text(s.tr(
                        "连接时会将此网络保存到本机。",
                        "The network is saved on this device when you connect.",
                    ))
                    .text_sm()
                    .muted();
                }
                if connect && state.import_task.is_none() {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text(s.tr("没有邀请？", "No invitation?")).muted();
                        if ui
                            .button(s.manual_card_title)
                            .ghost()
                            .icon(IconName::Plus)
                            .clicked()
                        {
                            state.navigate(Page::Profiles);
                            state.profile_page = ProfilePage::Create;
                        }
                    });
                }
            });
        });
}

fn networks(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    let t = ui.theme();
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.title(s.nav_profiles);
        ui.spacer();
        if ui
            .button(s.manual_card_title)
            .ghost()
            .icon(IconName::Plus)
            .disabled(state.import_task.is_some())
            .clicked()
        {
            state.profile_page = ProfilePage::Create;
        }
        if ui
            .button(s.btn_import)
            .outline()
            .icon(IconName::Link)
            .clicked()
        {
            state.profile_page = ProfilePage::Import;
        }
    });
    if state.config.profiles.is_empty() {
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(10)
            .children(|ui| {
                ui.text(s.empty_networks_title).muted();
                if ui
                    .button(s.tr("使用邀请链接加入", "Join with an invite"))
                    .primary()
                    .clicked()
                {
                    state.navigate(Page::Home);
                }
            });
        return;
    }
    let mut open = None;
    let active = state.config.active_profile_id.as_deref();
    let live = state.connection.is_connected() || state.connection.is_busy();
    let locked =
        state.connection.is_busy() || state.import_task.is_some() || state.relay_pending.is_some();
    ui.scroll().fill().children(|ui| {
        for profile in &state.config.profiles {
            let selected = active == Some(profile.id.as_str());
            ui.key(&profile.id, |ui| {
                ui.row()
                    .w_fill()
                    .h(62)
                    .gap(10)
                    .border_b(1, t.border)
                    .items_center()
                    .children(|ui| {
                        ui.text(&profile.remote.name)
                            .w_fill()
                            .truncate()
                            .font_medium()
                            .text_size(15)
                            .tooltip(&profile.remote.name);
                        if selected && live {
                            ui.text(state.connection_label())
                                .text_color(if state.ready() {
                                    t.success
                                } else {
                                    t.muted_foreground
                                });
                        } else {
                            connect_button(ui, state, cmds, profile, locked);
                        }
                        if ui.button(s.tr("管理", "Manage")).outline().clicked() {
                            open = Some(profile.id.clone());
                        }
                    });
            });
        }
    });
    if let Some(id) = open {
        state.profile_page = ProfilePage::Details(id);
    }
}

fn connect_button(
    ui: &mut Ui<'_>,
    state: &AppState,
    cmds: &mut Vec<UiCommand>,
    profile: &MeshProfile,
    locked: bool,
) {
    let s = state.strings();
    let live = state.connection.is_connected();
    let button = ui
        .button(if live {
            s.tr("切换网络", "Switch network")
        } else {
            s.btn_connect
        })
        .outline()
        .disabled(locked)
        .response();
    let proceed = if live {
        let title = if s.is_zh {
            format!("切换到「{}」？", profile.remote.name)
        } else {
            format!("Switch to {}?", profile.remote.name)
        };
        let message = if s.is_zh {
            format!(
                "将断开「{}」，联机游戏可能中断。",
                state.active_profile_name()
            )
        } else {
            format!(
                "This will disconnect {} and may interrupt your game.",
                state.active_profile_name()
            )
        };
        ui.popconfirm(&button, title)
            .description(message)
            .confirm(s.tr("断开并切换", "Disconnect and switch"))
            .confirmed()
    } else {
        button.clicked()
    };
    if proceed && !locked {
        cmds.push(UiCommand::ConnectProfile(profile.id.clone()));
    }
}

pub fn reconnect(ui: &mut Ui<'_>, state: &AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    ui.row().w_fill().items_center().gap(12).children(|ui| {
        ui.text(s.tr(
            "网络设置已更改，重新连接后生效。",
            "Network settings will apply on reconnect.",
        ))
        .w_fill();
        let button = ui
            .button(s.tr("立即重连", "Reconnect now"))
            .outline()
            .disabled(state.relay_pending.is_some())
            .response();
        if ui
            .popconfirm(&button, s.tr("重新连接？", "Reconnect?"))
            .description(s.tr(
                "当前联机游戏可能暂时中断。",
                "This may interrupt your current game.",
            ))
            .confirm(s.tr("重连", "Reconnect"))
            .confirmed()
            && let Some(id) = &state.config.active_profile_id
        {
            cmds.push(UiCommand::ConnectProfile(id.clone()));
        }
    });
}

pub fn copy_invite(ui: &mut Ui<'_>, profile: &MeshProfile, s: &Strings) {
    use cpui::CopyOutcome;
    let key = ("invite", &profile.id);
    let result = ui.take_copy_result(key);
    let now = std::time::Instant::now();
    let copied = ui.local_mut(
        key,
        || None,
        |until| {
            if let Some(outcome) = result {
                *until = (outcome == CopyOutcome::Copied).then(|| now + Duration::from_secs(2));
            }
            until.is_some_and(|when| when > now)
        },
    );
    if copied {
        ui.request_repaint_after(Duration::from_secs(2));
    }
    if result == Some(CopyOutcome::Failed) {
        ui.toast(s.tr("无法写入剪贴板。", "Could not write to the clipboard."))
            .danger();
    }
    let label = if copied {
        s.tr("邀请已复制", "Invite copied")
    } else {
        s.tr("复制邀请链接", "Copy invite link")
    };
    if ui
        .button(label)
        .icon(if copied {
            IconName::Check
        } else {
            IconName::Link
        })
        .outline()
        .tooltip(s.tr(
            "仅分享给可信好友，持有链接即可加入。",
            "Only share with trusted friends. Anyone with this link can join.",
        ))
        .clicked()
    {
        let invite = match &profile.source {
            meshlink_core::ProfileSource::Hosted {
                url, last_sha256, ..
            } => InviteLink::hosted(
                url.clone(),
                Some(profile.remote.name.clone()),
                last_sha256.clone(),
            ),
            meshlink_core::ProfileSource::Manual => InviteLink::inline(profile.remote.clone()),
        };
        match invite.encode() {
            Ok(link) => ui.copy_text_with_id(key, link),
            Err(_) => {
                ui.toast(s.tr("无法生成邀请链接。", "Could not create an invitation."))
                    .danger();
            }
        }
    }
}

fn details(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>, id: &str) {
    let s = state.strings();
    back(ui, state);
    let Some(profile) = state.config.profiles.iter().find(|p| p.id == id) else {
        state.profile_page = ProfilePage::List;
        return;
    };
    let selected = state.config.active_profile_id.as_deref() == Some(id);
    let live = selected && (state.connection.is_connected() || state.connection.is_busy());
    let locked =
        state.connection.is_busy() || state.import_task.is_some() || state.relay_pending.is_some();
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        ui.text(&profile.remote.name)
            .w_fill()
            .text_size(22)
            .font_semibold()
            .truncate();
        copy_invite(ui, profile, s);
        if live {
            if ui
                .button(s.btn_disconnect)
                .outline()
                .disabled(locked)
                .clicked()
            {
                cmds.push(UiCommand::Disconnect);
            }
        } else {
            connect_button(ui, state, cmds, profile, locked);
        }
    });
    ui.separator();
    ui.description_list().children(|list| {
        let engine = profile.effective_engine();
        list.item(s.field_engine)
            .text(format!("{} {}", engine.display_name(), engine.version()));
        if let Some(ip) = state.local_virtual_ip.filter(|_| live && state.ready()) {
            list.item(s.home_virtual_ip_prefix).text(ip);
        }
        if profile.hosted_url().is_none() {
            let (label, value) = match engine {
                EngineKind::EasyTier => (
                    s.tr("组网名", "Network name"),
                    profile
                        .remote
                        .easytier
                        .as_ref()
                        .map(|v| v.network_name.as_str()),
                ),
                EngineKind::Vnt => (
                    s.tr("组网码", "Network code"),
                    profile.remote.vnt.as_ref().map(|v| v.network_code.as_str()),
                ),
            };
            if let Some(name) = value.filter(|name| *name != profile.remote.name) {
                list.item(label).text(name);
            }
        }
    });
    if let Some(url) = profile.hosted_url() {
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.text(s.tr("配置来源", "Configuration URL")).muted();
            ui.text(url).w_fill().truncate_middle();
            ui.copy_button(url).small();
        });
        if selected {
            sync(ui, state, cmds);
        }
    }
    if ui
        .button(s.tr("连接优化", "Connection tuning"))
        .outline()
        .icon(IconName::Settings)
        .clicked()
    {
        state.profile_page = ProfilePage::Transport(id.into());
    }
    if live && state.needs_reconnect() && !locked {
        reconnect(ui, state, cmds);
    }
    if !live {
        ui.spacer();
        let button = ui
            .button(s.tr("删除网络", "Remove network"))
            .icon(IconName::Trash)
            .ghost()
            .disabled(locked)
            .response();
        if ui
            .popconfirm(
                &button,
                s.tr(
                    "从这台电脑删除此网络？",
                    "Remove this network from this PC?",
                ),
            )
            .description(s.tr(
                "重新加入时需要邀请链接或配置。",
                "You’ll need an invitation or configuration to rejoin.",
            ))
            .confirm(s.btn_remove)
            .danger()
            .confirmed()
        {
            cmds.push(UiCommand::RemoveProfile(id.into()));
        }
    }
}

pub fn sync(ui: &mut Ui<'_>, state: &AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    let danger = ui.theme().danger;
    let pending = state
        .config
        .active_profile()
        .is_some_and(|p| p.pending_update.is_some());
    ui.row().w_fill().gap(12).items_center().children(|ui| {
        if pending {
            ui.text(s.tr("托管配置有更新。", "An updated configuration is available."))
                .w_fill();
            if ui.button(s.btn_apply_update).outline().clicked() {
                cmds.push(UiCommand::ApplyPendingUpdate);
            }
        } else {
            match &state.hosted_status {
                HostedSyncStatus::Failed { message } => {
                    ui.text(s.tr(
                        "同步失败，仍在使用已保存的配置。",
                        "Sync failed. Your saved configuration is still in use.",
                    ))
                    .w_fill()
                    .text_color(danger);
                    ui.copy_button(message).small();
                }
                HostedSyncStatus::NotHosted => ui.spacer(),
                status => {
                    ui.text(s.hosted_status_label(status)).muted().w_fill();
                }
            }
            if ui
                .button(s.btn_check_updates)
                .outline()
                .icon(IconName::Refresh)
                .loading(state.sync_in_flight)
                .disabled(state.sync_in_flight)
                .clicked()
            {
                cmds.push(UiCommand::CheckHostedUpdate);
            }
        }
    });
}

fn create(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    back(ui, state);
    let danger = ui.theme().danger;
    ui.title(s.manual_card_title);
    let form = &mut state.profile_form;
    ui.column().w_fill().gap(12).children(|ui| {
        ui.segmented(&mut form.manual_engine).children(|seg| {
            seg.item(EngineKind::EasyTier, "EasyTier");
            seg.item(EngineKind::Vnt, "VNT");
        });
        let vnt = form.manual_engine == EngineKind::Vnt;
        let network = if vnt {
            s.tr("组网码", "Network code")
        } else {
            s.tr("网络名称", "Network name")
        };
        ui.row().w_fill().gap(16).children(|ui| {
            ui.field(network).children(|ui| {
                ui.text_input(&mut form.manual_network)
                    .autofocus()
                    .response()
            });
            ui.field(s.tr("显示名称（可选）", "Display name (optional)"))
                .children(|ui| {
                    ui.text_input(&mut form.manual_name)
                        .placeholder(s.placeholder_display_name)
                        .response()
                });
        });
        ui.field(if vnt {
            s.tr("密码（可选）", "Password (optional)")
        } else {
            s.tr("共享密钥（可选）", "Shared secret (optional)")
        })
        .children(|ui| {
            ui.text_input(&mut form.manual_secret)
                .password()
                .revealable()
                .response()
        });
        let server_label = if vnt {
            s.tr(
                "服务器地址（多个用逗号分隔）",
                "Server addresses (comma-separated)",
            )
        } else {
            s.tr(
                "中继地址（可选，多个用逗号分隔）",
                "Relay addresses (optional, comma-separated)",
            )
        };
        ui.field(server_label).children(|ui| {
            ui.text_input(&mut form.manual_server)
                .placeholder(if vnt {
                    "vnt2.rustvnt.com:29872"
                } else {
                    "tcp://relay.example.com:11010"
                })
                .response()
        });
        if let Some(error) = &form.error {
            ui.text(error).text_color(danger);
        }
        let invalid = form.manual_network.trim().is_empty()
            || (vnt
                && !form
                    .manual_server
                    .split(',')
                    .any(|item| !item.trim().is_empty()));
        if ui
            .button(s.tr("保存网络", "Save network"))
            .primary()
            .disabled(invalid || state.import_task.is_some() || state.connection.is_busy())
            .clicked()
        {
            cmds.push(UiCommand::CreateManualProfile {
                name: form.manual_name.clone(),
                engine: form.manual_engine,
                network: form.manual_network.clone(),
                secret: form.manual_secret.clone(),
                server: form.manual_server.clone(),
            });
        }
    });
}
