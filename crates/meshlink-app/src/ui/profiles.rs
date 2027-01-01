mod transport;

use self::transport::transport;
use crate::controller::UiCommand;
use crate::i18n::Strings;
use crate::state::{AppState, Page, ProfileFormState, ProfilePage};
use cpui::{IconName, Ui};
use meshlink_core::{EngineKind, HostedConfig, HostedSyncStatus, InviteLink, MeshProfile};
use std::time::Duration;

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    match state.profile_page.clone() {
        ProfilePage::List => networks(ui, state, cmds),
        ProfilePage::Import => invite(ui, state, cmds, false),
        ProfilePage::Create => manual(ui, state, cmds, None),
        ProfilePage::Edit(id) => manual(ui, state, cmds, Some(&id)),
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

// 切换引擎后本机仍保留另一套参数，分享时不能把它的密钥一起发出去。
fn shared_manual_config(profile: &MeshProfile) -> HostedConfig {
    let mut cfg = profile.remote.clone();
    cfg.profile_id.clone_from(&profile.id);
    cfg.engine = profile.effective_engine();
    match cfg.engine {
        EngineKind::EasyTier => cfg.vnt = None,
        EngineKind::Vnt => cfg.easytier = None,
    }
    cfg
}

fn hosted_json(profile: &MeshProfile) -> anyhow::Result<String> {
    let cfg = shared_manual_config(profile);
    cfg.validate()?;
    Ok(serde_json::to_string_pretty(&cfg)?)
}

fn copy_hosted_config(ui: &mut Ui<'_>, profile: &MeshProfile, s: &Strings) {
    let key = ("hosted-config", &profile.id);
    if let Some(result) = ui.take_copy_result(key) {
        if result == cpui::CopyOutcome::Copied {
            ui.toast(s.tr(
                "已复制配置，请保存为 meshlink.json。",
                "Configuration copied. Save it as meshlink.json.",
            ));
        } else {
            ui.toast(s.tr("无法写入剪贴板。", "Could not write to the clipboard."))
                .danger();
        }
    }
    let button = ui
        .button(s.tr("复制托管配置", "Copy hosted config"))
        .outline()
        .response();
    if ui.popconfirm(&button, s.tr("复制 JSON 配置？", "Copy JSON configuration?"))
        .description(s.tr(
            "配置包含组网密钥。请妥善保管文件和链接。此操作不会上传配置。",
            "The file includes the network secret. Keep it and its URL private. Nothing is uploaded.",
        ))
        .confirm(s.tr("复制", "Copy"))
        .confirmed()
    {
        match hosted_json(profile) {
            Ok(json) => ui.copy_text_with_id(key, json),
            Err(_) => {
                ui.toast(s.tr("无法生成托管配置。", "Could not create the configuration.")).danger();
            }
        }
    }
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
            meshlink_core::ProfileSource::Manual => {
                InviteLink::inline(shared_manual_config(profile))
            }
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
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        if profile.hosted_url().is_none()
            && ui
                .button(s.tr("编辑网络", "Edit network"))
                .outline()
                .icon(IconName::Edit)
                .disabled(locked)
                .clicked()
        {
            state.profile_form = ProfileFormState::for_edit(profile);
            state.profile_page = ProfilePage::Edit(id.into());
        }
        if ui
            .button(s.tr("连接优化", "Connection tuning"))
            .outline()
            .icon(IconName::Settings)
            .clicked()
        {
            state.profile_page = ProfilePage::Transport(id.into());
        }
        if profile.hosted_url().is_none() {
            copy_hosted_config(ui, profile, s);
        }
    });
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

fn manual(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>, edit_id: Option<&str>) {
    let s = state.strings();
    let mut cancel = false;
    if edit_id.is_some() {
        ui.title(s.tr("编辑网络", "Edit network"));
        cancel = super::dialogs::back_pressed(ui);
    } else {
        back(ui, state);
        ui.title(s.manual_card_title);
    }
    let danger = ui.theme().danger;
    let locked =
        state.import_task.is_some() || state.connection.is_busy() || state.relay_pending.is_some();
    let form = &mut state.profile_form;
    ui.column().w_fill().gap(12).children(|ui| {
        if ui
            .segmented(&mut form.manual_engine)
            .aria_label(s.field_engine)
            .children(|seg| {
                seg.item(EngineKind::EasyTier, "EasyTier");
                seg.item(EngineKind::Vnt, "VNT");
            })
        {
            form.error = None;
        }
        let vnt = form.manual_engine == EngineKind::Vnt;
        let fields = if vnt {
            &mut form.vnt
        } else {
            &mut form.easytier
        };
        let network = if vnt {
            s.tr("组网码", "Network code")
        } else {
            s.tr("网络名称", "Network name")
        };
        ui.key((edit_id, vnt), |ui| {
            ui.row().w_fill().gap(16).children(|ui| {
                ui.field(network)
                    .children(|ui| ui.text_input(&mut fields.network).autofocus().response());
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
                ui.text_input(&mut fields.secret)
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
                ui.text_input(&mut fields.server)
                    .placeholder(if vnt {
                        "vnt2.rustvnt.com:29872"
                    } else {
                        "tcp://relay.example.com:11010"
                    })
                    .response()
            });
        });
        if let Some(error) = &form.error {
            ui.text(error).text_color(danger);
        } else if edit_id.is_some() {
            ui.text(s.tr(
                "已发出的邀请不会自动更新。更改组网信息后，请重新分享邀请。",
                "Existing invites won't update. Share a new invite after changing network details.",
            ))
            .muted()
            .text_sm();
        }
        let invalid = fields.network.trim().is_empty()
            || (vnt && !fields.server.split(',').any(|item| !item.trim().is_empty()));
        ui.row().items_center().gap(10).children(|ui| {
            let save = if edit_id.is_some() {
                s.tr("保存修改", "Save changes")
            } else {
                s.tr("保存网络", "Save network")
            };
            if ui
                .button(save)
                .primary()
                .disabled(invalid || locked)
                .clicked()
            {
                cmds.push(UiCommand::SaveManualProfile);
            }
            if edit_id.is_some() && ui.button(s.tr("取消", "Cancel")).ghost().clicked() {
                cancel = true;
            }
        });
    });
    if cancel && let Some(id) = edit_id {
        state.navigate(Page::Profiles);
        state.profile_page = ProfilePage::Details(id.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_export_only_contains_the_shared_engine_and_preserves_the_local_id() {
        let mut profile = MeshProfile::new_manual(HostedConfig::default());
        profile.remote.profile_id.clear();
        profile.overrides.transport.easytier_compress = Some(false);
        profile.remote.easytier.as_mut().unwrap().network_secret = "et-only".into();
        profile.remote.vnt.as_mut().unwrap().password = "vnt-only".into();
        for engine in [EngineKind::EasyTier, EngineKind::Vnt] {
            profile.overrides.engine_override = Some(engine);
            let json = hosted_json(&profile).unwrap();
            let config = HostedConfig::parse_auto(&json, None).unwrap();
            assert_eq!(config.profile_id, profile.id);
            assert_eq!(config.engine, engine);
            assert_eq!(config.easytier.is_some(), engine == EngineKind::EasyTier);
            assert_eq!(config.vnt.is_some(), engine == EngineKind::Vnt);
            assert_eq!(
                config.active_network_secret(engine),
                profile.remote.active_network_secret(engine)
            );
            assert!(!json.contains("overrides"));
            if let Some(et) = config.easytier {
                assert!(et.compress);
            }
        }
    }
}
