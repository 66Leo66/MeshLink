use meshlink_core::{RoutePath, ThemeMode};

/// Semantic color helpers tuned for MeshLink's dark-first gaming utility aesthetic.
pub fn latency_color(ms: Option<f64>) -> (u8, u8, u8) {
    match ms {
        Some(v) if v <= 35.0 => (52, 211, 153),  // crisp emerald
        Some(v) if v <= 90.0 => (251, 191, 36),  // warm amber
        Some(_) => (248, 113, 113),              // coral red
        None => (148, 163, 184),                 // slate muted
    }
}

pub fn route_color(route: &RoutePath) -> (u8, u8, u8) {
    match route {
        RoutePath::Direct => (52, 211, 153),          // emerald
        RoutePath::Relayed { .. } => (251, 191, 36),  // amber
        RoutePath::ServerRelayed { .. } => (96, 165, 250), // sky blue
        RoutePath::Unknown => (148, 163, 184),        // slate
    }
}

pub fn theme_label(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => "System",
        ThemeMode::Dark => "Dark",
        ThemeMode::Light => "Light",
    }
}

pub const ACCENT_CYAN: (u8, u8, u8) = (56, 189, 248);
pub const STATUS_CONNECTED: (u8, u8, u8) = (52, 211, 153);
pub const STATUS_CONNECTING: (u8, u8, u8) = (251, 191, 36);
pub const STATUS_DISCONNECTED: (u8, u8, u8) = (100, 116, 139);
pub const STATUS_ERROR: (u8, u8, u8) = (248, 113, 113);
