use cpui::{Color, Theme};

pub fn desktop_theme(dark: bool) -> Theme {
    let mut t = if dark { Theme::dark() } else { Theme::light() };
    if dark {
        t.accent = Color::hex(0x2f65ce);
        t.accent_hover = Color::hex(0x3b70d8);
        t.accent_active = Color::hex(0x2658b8);
        t.accent_foreground = Color::hex(0xffffff);
        t.danger = Color::hex(0xf87171);
    } else {
        t.success = Color::hex(0x13744c);
        t.warning = Color::hex(0x8a4b0f);
        t.danger = Color::hex(0xb42b36);
    }
    t.ring = t.accent.alpha(0.5);
    t.shadow = t.shadow.alpha(0.12);
    t
}

pub const ACCENT_CYAN: (u8, u8, u8) = (56, 189, 248);
