use cpui::Locale;
use meshlink_core::{ConnectionState, HostedSyncStatus, Language, RoutePath, SpeedtestDirection, SpeedtestProtocol};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedLang {
    En,
    ZhCn,
}

pub fn resolve_lang(pref: Language) -> ResolvedLang {
    match pref {
        Language::En => ResolvedLang::En,
        Language::ZhCn => ResolvedLang::ZhCn,
        Language::Auto => {
            let sys = Locale::system();
            if sys == Locale::zh_cn() || sys == Locale::zh_tw() {
                ResolvedLang::ZhCn
            } else {
                ResolvedLang::En
            }
        }
    }
}

pub fn cpui_locale(lang: ResolvedLang) -> Locale {
    match lang {
        ResolvedLang::En => Locale::en(),
        ResolvedLang::ZhCn => Locale::zh_cn(),
    }
}

pub fn strings(lang: ResolvedLang) -> &'static Strings {
    match lang {
        ResolvedLang::En => &EN,
        ResolvedLang::ZhCn => &ZH_CN,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityTone {
    Good,
    Fair,
    Poor,
    Idle,
}

pub struct Strings {
    // Brand & navigation
    pub app_subtitle: &'static str,
    pub menu_heading: &'static str,
    pub nav_home: &'static str,
    pub nav_nodes: &'static str,
    pub nav_speedtest: &'static str,
    pub nav_profiles: &'static str,
    pub nav_settings: &'static str,

    // Tray menu
    pub tray_show: &'static str,
    pub tray_connect: &'static str,
    pub tray_disconnect: &'static str,
    pub tray_quit: &'static str,

    // Connection state
    pub status_disconnected: &'static str,
    pub status_connecting: &'static str,
    pub status_connected: &'static str,
    pub status_disconnecting: &'static str,
    pub status_error: &'static str,
    pub no_network_selected: &'static str,

    // Quality verdicts
    pub quality_smooth: &'static str,
    pub quality_playable: &'static str,
    pub quality_lagging: &'static str,
    pub quality_waiting: &'static str,

    // Charts
    pub chart_traffic: &'static str,
    pub chart_ping_loss: &'static str,
    pub chart_peak_prefix: &'static str,
    pub chart_loss_label: &'static str,
    pub chart_no_data: &'static str,
    pub chart_throughput_title: &'static str,

    // Home
    pub home_subtitle: &'static str,
    pub home_ready_hint: &'static str,
    pub home_virtual_ip_prefix: &'static str,
    pub btn_connect: &'static str,
    pub btn_connecting: &'static str,
    pub btn_disconnect: &'static str,
    pub stat_peers_online: &'static str,
    pub stat_in_mesh: &'static str,
    pub stat_avg_latency: &'static str,
    pub stat_hosted_config: &'static str,
    pub hosted_local: &'static str,
    pub hosted_synced: &'static str,
    pub hosted_up_to_date: &'static str,
    pub hosted_update_ready: &'static str,
    pub hosted_sync_error: &'static str,
    pub quick_join_title: &'static str,
    pub quick_join_manage: &'static str,
    pub quick_join_desc: &'static str,
    pub quick_join_placeholder: &'static str,
    pub btn_import: &'static str,

    // Nodes
    pub nodes_subtitle: &'static str,
    pub tab_peers: &'static str,
    pub tab_servers: &'static str,
    pub filter_peers_placeholder: &'static str,
    pub col_node: &'static str,
    pub col_virtual_ip: &'static str,
    pub col_route: &'static str,
    pub col_latency: &'static str,
    pub col_loss: &'static str,
    pub col_tx_rx: &'static str,
    pub col_server_relay: &'static str,
    pub col_status: &'static str,
    pub col_version: &'static str,
    pub empty_peers: &'static str,
    pub empty_servers: &'static str,
    pub badge_you: &'static str,
    pub badge_this_device: &'static str,
    pub badge_no_relay: &'static str,
    pub badge_idle: &'static str,
    pub route_direct: &'static str,
    pub route_relay_prefix: &'static str,
    pub route_server_prefix: &'static str,
    pub route_unknown: &'static str,
    pub detail_forward_route: &'static str,
    pub detail_reverse_route: &'static str,
    pub detail_no_reverse_route: &'static str,
    pub detail_you_node: &'static str,
    pub detail_disallow_relay: &'static str,
    pub detail_disallow_relay_desc: &'static str,
    pub btn_ping_probe: &'static str,
    pub btn_run_speedtest: &'static str,

    // Speed Test
    pub speedtest_subtitle: &'static str,
    pub speedtest_ready: &'static str,
    pub speedtest_manual_switch: &'static str,
    pub speedtest_server_label: &'static str,
    pub speedtest_target_peer: &'static str,
    pub speedtest_no_peers: &'static str,
    pub speedtest_protocol: &'static str,
    pub speedtest_direction: &'static str,
    pub speedtest_duration: &'static str,
    pub speedtest_streams: &'static str,
    pub speedtest_target_mbps: &'static str,
    pub dir_upload: &'static str,
    pub dir_download: &'static str,
    pub dir_bidir: &'static str,
    pub btn_start_speedtest: &'static str,
    pub btn_running: &'static str,
    pub stat_send: &'static str,
    pub stat_receive: &'static str,
    pub stat_jitter: &'static str,
    pub stat_loss: &'static str,
    pub col_target: &'static str,
    pub col_mode: &'static str,
    pub col_jitter_loss: &'static str,
    pub empty_speedtest_history: &'static str,

    // Profiles / Networks
    pub profiles_subtitle: &'static str,
    pub import_card_title: &'static str,
    pub import_placeholder: &'static str,
    pub saved_networks_title: &'static str,
    pub btn_check_updates: &'static str,
    pub btn_apply_update: &'static str,
    pub empty_networks_title: &'static str,
    pub empty_networks_desc: &'static str,
    pub badge_active: &'static str,
    pub btn_use: &'static str,
    pub btn_remove: &'static str,
    pub manual_card_title: &'static str,
    pub field_display_name: &'static str,
    pub placeholder_display_name: &'static str,
    pub field_engine: &'static str,
    pub field_network_code: &'static str,
    pub placeholder_network_code: &'static str,
    pub field_secret: &'static str,
    pub placeholder_secret: &'static str,
    pub field_server_addrs: &'static str,
    pub btn_create_profile: &'static str,

    // Settings
    pub settings_subtitle: &'static str,
    pub settings_general: &'static str,
    pub field_nickname: &'static str,
    pub desc_nickname: &'static str,
    pub placeholder_nickname: &'static str,
    pub field_language: &'static str,
    pub lang_auto: &'static str,
    pub lang_en: &'static str,
    pub lang_zh_cn: &'static str,
    pub field_appearance: &'static str,
    pub theme_system: &'static str,
    pub theme_dark: &'static str,
    pub theme_light: &'static str,
    pub switch_minimize_tray: &'static str,
    pub desc_minimize_tray: &'static str,
    pub switch_lan_broadcast: &'static str,
    pub switch_auto_apply: &'static str,
    pub field_rpc_port: &'static str,
    pub desc_rpc_port: &'static str,
    pub btn_save_settings: &'static str,
    pub diag_log_title: &'static str,
    pub empty_logs: &'static str,

    // Incoming iperf3 modal
    pub iperf_dialog_title: &'static str,
    pub iperf_field_protocol: &'static str,
    pub iperf_field_direction: &'static str,
    pub iperf_field_duration: &'static str,
    pub iperf_field_streams: &'static str,
    pub btn_decline: &'static str,
    pub btn_accept: &'static str,
    pub is_zh: bool,
}

impl Strings {
    pub fn connection_label(&self, conn: &ConnectionState) -> &'static str {
        match conn {
            ConnectionState::Disconnected => self.status_disconnected,
            ConnectionState::Connecting { .. } => self.status_connecting,
            ConnectionState::Connected { .. } => self.status_connected,
            ConnectionState::Disconnecting { .. } => self.status_disconnecting,
            ConnectionState::Error { .. } => self.status_error,
        }
    }

    pub fn route_short_label(&self, route: &RoutePath) -> String {
        match route {
            RoutePath::Direct => self.route_direct.to_string(),
            RoutePath::Relayed { hops } => {
                let labels: Vec<&str> = hops.iter().map(|h| h.label.as_str()).collect();
                format!("{} {}", self.route_relay_prefix, labels.join(" → "))
            }
            RoutePath::ServerRelayed { server } => {
                format!("{} {server}", self.route_server_prefix)
            }
            RoutePath::Unknown => self.route_unknown.to_string(),
        }
    }

    pub fn hosted_status_label(&self, status: &HostedSyncStatus) -> &'static str {
        match status {
            HostedSyncStatus::NotHosted => self.hosted_local,
            HostedSyncStatus::Synced { .. } => self.hosted_synced,
            HostedSyncStatus::UpToDate { .. } => self.hosted_up_to_date,
            HostedSyncStatus::UpdateAvailable { .. } => self.hosted_update_ready,
            HostedSyncStatus::Failed { .. } => self.hosted_sync_error,
        }
    }

    pub fn direction_label(&self, dir: SpeedtestDirection) -> &'static str {
        match dir {
            SpeedtestDirection::Upload => self.dir_upload,
            SpeedtestDirection::Download => self.dir_download,
            SpeedtestDirection::Bidir => self.dir_bidir,
        }
    }

    pub fn quality_verdict(&self, latency_ms: Option<f64>, loss_pct: Option<f64>) -> (&'static str, QualityTone) {
        let Some(ms) = latency_ms else {
            return (self.quality_waiting, QualityTone::Idle);
        };
        let loss = loss_pct.unwrap_or(0.0);
        if ms > 90.0 || loss >= 3.0 {
            (self.quality_lagging, QualityTone::Poor)
        } else if ms > 40.0 || loss >= 0.5 {
            (self.quality_playable, QualityTone::Fair)
        } else {
            (self.quality_smooth, QualityTone::Good)
        }
    }

    pub fn relay_overrides_label(&self, count: usize) -> String {
        if self.is_zh {
            format!("已保留 {count} 项本地中转设置")
        } else {
            format!("{count} local relay override(s) preserved")
        }
    }

    pub fn hosted_rev_badge(&self, rev: u64) -> String {
        if self.is_zh {
            format!("托管配置 rev {rev}")
        } else {
            format!("Hosted rev {rev}")
        }
    }

    pub fn update_available_badge(&self, rev: u64) -> String {
        if self.is_zh {
            format!("有可用更新（rev {rev}）")
        } else {
            format!("Update available (rev {rev})")
        }
    }

    pub fn node_meta_line(&self, id: &str, nat: &str, engine_ver: &str) -> String {
        if self.is_zh {
            format!("ID: {id}  ·  NAT: {nat}  ·  内核: {engine_ver}")
        } else {
            format!("ID: {id}  ·  NAT: {nat}  ·  Engine: {engine_ver}")
        }
    }

    pub fn iperf_request_desc(&self, nickname: &str, ip: &str) -> String {
        if self.is_zh {
            format!("{nickname} ({ip}) 请求与你进行一次带宽测速。")
        } else {
            format!("{nickname} ({ip}) wants to run a bandwidth test with you.")
        }
    }

    pub fn seconds_label(&self, secs: u64) -> String {
        if self.is_zh {
            format!("{secs} 秒")
        } else {
            format!("{secs} seconds")
        }
    }

    pub fn speedtest_mode_label(&self, proto: SpeedtestProtocol, dir: SpeedtestDirection) -> String {
        format!("{} {}", proto.label(), self.direction_label(dir))
    }

    pub fn tray_tooltip(&self, conn: &ConnectionState) -> String {
        format!("MeshLink — {}", self.connection_label(conn))
    }
}

pub static EN: Strings = Strings {
    app_subtitle: "Gaming Mesh",
    menu_heading: "MENU",
    nav_home: "Home",
    nav_nodes: "Nodes",
    nav_speedtest: "Speed Test",
    nav_profiles: "Networks",
    nav_settings: "Settings",

    tray_show: "Show MeshLink",
    tray_connect: "Connect",
    tray_disconnect: "Disconnect",
    tray_quit: "Quit",

    status_disconnected: "Disconnected",
    status_connecting: "Connecting…",
    status_connected: "Connected",
    status_disconnecting: "Disconnecting…",
    status_error: "Connection Error",
    no_network_selected: "No network selected",

    quality_smooth: "Smooth",
    quality_playable: "Playable",
    quality_lagging: "Lagging",
    quality_waiting: "Waiting",

    chart_traffic: "Live Traffic",
    chart_ping_loss: "Ping & Loss",
    chart_peak_prefix: "Peak",
    chart_loss_label: "Loss",
    chart_no_data: "Waiting for traffic samples…",
    chart_throughput_title: "Throughput Over Time (Mbps)",

    home_subtitle: "One-click private LAN mesh for playing with friends.",
    home_ready_hint: "Ready to join your friends' mesh network.",
    home_virtual_ip_prefix: "Virtual IP",
    btn_connect: "Connect",
    btn_connecting: "Connecting…",
    btn_disconnect: "Disconnect",
    stat_peers_online: "Peers Online",
    stat_in_mesh: "in mesh",
    stat_avg_latency: "Avg Latency",
    stat_hosted_config: "Hosted Config",
    hosted_local: "Local Profile",
    hosted_synced: "Synced",
    hosted_up_to_date: "Up to Date",
    hosted_update_ready: "Update Ready",
    hosted_sync_error: "Sync Error",
    quick_join_title: "Quick Join",
    quick_join_manage: "Manage Networks",
    quick_join_desc: "Paste a friend's meshlink:// invite link or hosted config URL to join instantly.",
    quick_join_placeholder: "meshlink://v1/... or https://example.com/meshlink.toml",
    btn_import: "Import",

    nodes_subtitle: "Inspect peers, servers, hop-by-hop routes, and relay controls.",
    tab_peers: "Peers",
    tab_servers: "Servers",
    filter_peers_placeholder: "Filter peers by name, IP, or ID…",
    col_node: "Node",
    col_virtual_ip: "Virtual IP",
    col_route: "Route",
    col_latency: "Latency",
    col_loss: "Loss",
    col_tx_rx: "TX / RX",
    col_server_relay: "Server / Relay",
    col_status: "Status",
    col_version: "Version",
    empty_peers: "Connect to a network to see peers here.",
    empty_servers: "No servers configured for this profile.",
    badge_you: "You",
    badge_this_device: "This Device",
    badge_no_relay: "No Relay",
    badge_idle: "Idle",
    route_direct: "Direct P2P",
    route_relay_prefix: "Relay:",
    route_server_prefix: "Server:",
    route_unknown: "Unknown",
    detail_forward_route: "Forward Route (You → Peer)",
    detail_reverse_route: "Reverse Route (Peer → You, via RPC)",
    detail_no_reverse_route: "Not yet reported by peer RPC.",
    detail_you_node: "You",
    detail_disallow_relay: "Disallow this peer as relay",
    detail_disallow_relay_desc: "Blocks transit traffic from routing through this peer while keeping direct P2P communication open.",
    btn_ping_probe: "Ping / Jitter Probe",
    btn_run_speedtest: "Run Speed Test (iperf3)",

    speedtest_subtitle: "End-to-end iperf3 quality test (pure Rust riperf3, requires peer approval).",
    speedtest_ready: "Ready",
    speedtest_manual_switch: "Test standalone iperf3 -s address",
    speedtest_server_label: "Server (host:port)",
    speedtest_target_peer: "Target Peer",
    speedtest_no_peers: "No online peers available",
    speedtest_protocol: "Protocol",
    speedtest_direction: "Direction",
    speedtest_duration: "Duration (s)",
    speedtest_streams: "Streams",
    speedtest_target_mbps: "Target Mbps",
    dir_upload: "Upload",
    dir_download: "Download",
    dir_bidir: "Bidirectional",
    btn_start_speedtest: "Start Speed Test",
    btn_running: "Running…",
    stat_send: "Send",
    stat_receive: "Receive",
    stat_jitter: "Jitter",
    stat_loss: "Loss",
    col_target: "Target",
    col_mode: "Mode",
    col_jitter_loss: "Jitter / Loss",
    empty_speedtest_history: "No speed tests recorded yet.",

    profiles_subtitle: "Switch meshes, import hosted configs, or generate invite links for friends.",
    import_card_title: "Import Invite Link or Hosted Config URL",
    import_placeholder: "meshlink://v1/... or https://gist.githubusercontent.com/.../meshlink.toml",
    saved_networks_title: "Saved Networks",
    btn_check_updates: "Check Hosted Updates",
    btn_apply_update: "Apply Update",
    empty_networks_title: "No networks yet",
    empty_networks_desc: "Paste an invite link above or create a manual profile below.",
    badge_active: "Active",
    btn_use: "Use",
    btn_remove: "Remove",
    manual_card_title: "Create Manual Profile",
    field_display_name: "Display Name",
    placeholder_display_name: "Friday Squad LAN",
    field_engine: "Engine",
    field_network_code: "Network Name / Code",
    placeholder_network_code: "my-gaming-mesh",
    field_secret: "Shared Secret / Password",
    placeholder_secret: "optional-secret",
    field_server_addrs: "Relay / Server Address(es) (comma separated)",
    btn_create_profile: "Create Profile",

    settings_subtitle: "Personalize MeshLink and inspect engine diagnostic logs.",
    settings_general: "General",
    field_nickname: "Display Nickname",
    desc_nickname: "Shown to friends on the Nodes page and in speed test requests.",
    placeholder_nickname: "Player",
    field_language: "Language",
    lang_auto: "Auto",
    lang_en: "English",
    lang_zh_cn: "简体中文",
    field_appearance: "Appearance",
    theme_system: "System",
    theme_dark: "Dark",
    theme_light: "Light",
    switch_minimize_tray: "Minimize to system tray when closing while connected",
    desc_minimize_tray: "Clicking X always closes the app when disconnected.",
    switch_lan_broadcast: "Forward LAN game broadcasts (WinIPBroadcast-style)",
    switch_auto_apply: "Auto-apply hosted configuration updates",
    field_rpc_port: "MeshLink RPC Port",
    desc_rpc_port: "TCP port bound on the virtual mesh IP for telemetry & iperf3 prompts.",
    btn_save_settings: "Save Settings",
    diag_log_title: "Diagnostics Log",
    empty_logs: "No log entries yet.",

    iperf_dialog_title: "Incoming Speed Test Request",
    iperf_field_protocol: "Protocol",
    iperf_field_direction: "Direction",
    iperf_field_duration: "Duration",
    iperf_field_streams: "Streams",
    btn_decline: "Decline",
    btn_accept: "Accept",
    is_zh: false,
};

pub static ZH_CN: Strings = Strings {
    app_subtitle: "好友联机加速",
    menu_heading: "菜单",
    nav_home: "首页",
    nav_nodes: "节点",
    nav_speedtest: "测速",
    nav_profiles: "网络",
    nav_settings: "设置",

    tray_show: "显示主界面",
    tray_connect: "连接",
    tray_disconnect: "断开连接",
    tray_quit: "退出",

    status_disconnected: "未连接",
    status_connecting: "正在连接…",
    status_connected: "已连接",
    status_disconnecting: "正在断开…",
    status_error: "连接出错",
    no_network_selected: "未选择网络",

    quality_smooth: "流畅",
    quality_playable: "良好",
    quality_lagging: "波动",
    quality_waiting: "等待数据",

    chart_traffic: "实时流量",
    chart_ping_loss: "延迟与丢包",
    chart_peak_prefix: "峰值",
    chart_loss_label: "丢包",
    chart_no_data: "正在采集网络数据…",
    chart_throughput_title: "吞吐速率曲线 (Mbps)",

    home_subtitle: "一键组建私密虚拟局域网，与好友畅快联机。",
    home_ready_hint: "已就绪，点击右侧按钮加入好友网络。",
    home_virtual_ip_prefix: "虚拟 IP",
    btn_connect: "连接",
    btn_connecting: "连接中…",
    btn_disconnect: "断开",
    stat_peers_online: "在线好友",
    stat_in_mesh: "已入网",
    stat_avg_latency: "平均延迟",
    stat_hosted_config: "托管配置",
    hosted_local: "本地配置",
    hosted_synced: "已同步",
    hosted_up_to_date: "已是最新",
    hosted_update_ready: "有可用更新",
    hosted_sync_error: "同步失败",
    quick_join_title: "快速加入",
    quick_join_manage: "管理网络",
    quick_join_desc: "粘贴好友分享的 meshlink:// 邀请链接或托管配置 URL 即可一键加入。",
    quick_join_placeholder: "meshlink://v1/... 或 https://example.com/meshlink.toml",
    btn_import: "导入",

    nodes_subtitle: "查看好友与服务器状态、逐跳路由路径以及中转控制。",
    tab_peers: "好友节点",
    tab_servers: "服务器",
    filter_peers_placeholder: "按名称、IP 或 ID 搜索节点…",
    col_node: "节点",
    col_virtual_ip: "虚拟 IP",
    col_route: "路由",
    col_latency: "延迟",
    col_loss: "丢包",
    col_tx_rx: "发送 / 接收",
    col_server_relay: "服务器 / 中转",
    col_status: "状态",
    col_version: "版本",
    empty_peers: "连接网络后将在此显示好友节点。",
    empty_servers: "当前配置未设置服务器。",
    badge_you: "本机",
    badge_this_device: "当前设备",
    badge_no_relay: "禁用中转",
    badge_idle: "空闲",
    route_direct: "直连 P2P",
    route_relay_prefix: "中转:",
    route_server_prefix: "服务器:",
    route_unknown: "未知",
    detail_forward_route: "去程路由（你 → 对端）",
    detail_reverse_route: "回程路由（对端 → 你，RPC 同步）",
    detail_no_reverse_route: "对端尚未上报回程路由。",
    detail_you_node: "本机",
    detail_disallow_relay: "禁止该节点为我中转流量",
    detail_disallow_relay_desc: "阻止其他流量经由该节点转发，但仍保留与其直连通信。",
    btn_ping_probe: "延迟 / 抖动探测",
    btn_run_speedtest: "发起测速 (iperf3)",

    speedtest_subtitle: "端到端 iperf3 质量测速（内置纯 Rust riperf3，需对端同意）。",
    speedtest_ready: "就绪",
    speedtest_manual_switch: "测试独立 iperf3 -s 地址",
    speedtest_server_label: "服务器地址 (host:port)",
    speedtest_target_peer: "目标好友",
    speedtest_no_peers: "暂无在线好友",
    speedtest_protocol: "协议",
    speedtest_direction: "方向",
    speedtest_duration: "时长 (秒)",
    speedtest_streams: "并发流",
    speedtest_target_mbps: "目标 Mbps",
    dir_upload: "上传",
    dir_download: "下载",
    dir_bidir: "双向",
    btn_start_speedtest: "开始测速",
    btn_running: "测速中…",
    stat_send: "上传",
    stat_receive: "下载",
    stat_jitter: "抖动",
    stat_loss: "丢包",
    col_target: "目标",
    col_mode: "模式",
    col_jitter_loss: "抖动 / 丢包",
    empty_speedtest_history: "暂无测速记录。",

    profiles_subtitle: "切换网络、导入托管配置，或生成邀请链接分享给好友。",
    import_card_title: "导入邀请链接或托管配置 URL",
    import_placeholder: "meshlink://v1/... 或 https://gist.githubusercontent.com/.../meshlink.toml",
    saved_networks_title: "已保存的网络",
    btn_check_updates: "检查托管更新",
    btn_apply_update: "应用更新",
    empty_networks_title: "还没有网络配置",
    empty_networks_desc: "可在上方粘贴邀请链接，或在下方手动创建网络。",
    badge_active: "当前",
    btn_use: "启用",
    btn_remove: "删除",
    manual_card_title: "手动创建网络",
    field_display_name: "网络名称",
    placeholder_display_name: "周末开黑局域网",
    field_engine: "内核引擎",
    field_network_code: "网络名 / 组网码",
    placeholder_network_code: "my-gaming-mesh",
    field_secret: "共享密钥 / 密码",
    placeholder_secret: "可选密码",
    field_server_addrs: "中转 / 服务器地址（逗号分隔）",
    btn_create_profile: "创建配置",

    settings_subtitle: "个性化 MeshLink 并查看引擎诊断日志。",
    settings_general: "常规",
    field_nickname: "显示昵称",
    desc_nickname: "在节点列表和测速请求中向好友展示。",
    placeholder_nickname: "玩家",
    field_language: "语言",
    lang_auto: "跟随系统",
    lang_en: "English",
    lang_zh_cn: "简体中文",
    field_appearance: "外观",
    theme_system: "跟随系统",
    theme_dark: "深色",
    theme_light: "浅色",
    switch_minimize_tray: "连接时点击关闭最小化到系统托盘",
    desc_minimize_tray: "未连接时点击 X 将直接退出程序。",
    switch_lan_broadcast: "转发局域网游戏广播（类似 WinIPBroadcast）",
    switch_auto_apply: "自动应用托管配置更新",
    field_rpc_port: "MeshLink RPC 端口",
    desc_rpc_port: "绑定在虚拟网卡 IP 上，用于状态同步与测速请求。",
    btn_save_settings: "保存设置",
    diag_log_title: "诊断日志",
    empty_logs: "暂无日志。",

    iperf_dialog_title: "收到测速请求",
    iperf_field_protocol: "协议",
    iperf_field_direction: "方向",
    iperf_field_duration: "时长",
    iperf_field_streams: "并发流",
    btn_decline: "拒绝",
    btn_accept: "接受",
    is_zh: true,
};
