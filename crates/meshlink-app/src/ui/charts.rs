use crate::i18n::{QualityTone, Strings};
use crate::state::{MetricPoint, format_latency, format_loss, format_speed};
use crate::theme::ACCENT_CYAN;
use crate::ui::rgb;
use cpui::{
    Color, ColorStop, FillRule, GradientShape, LineCap, Path, Rect, Sizing, StrokeStyle, Tone, Ui,
};
use meshlink_core::SpeedtestSample;
use std::collections::VecDeque;

const UPLOAD_RGB: (u8, u8, u8) = (52, 211, 153);   // emerald
const DOWNLOAD_RGB: (u8, u8, u8) = (56, 189, 248); // sky cyan
const LOSS_RGB: (u8, u8, u8) = (248, 113, 113);    // coral red
const AMBER_RGB: (u8, u8, u8) = (251, 191, 36);    // warm amber

/// Builds a smooth quadratic-midpoint stroke path and a matching closed area fill path.
fn build_smooth_paths(points: &[(f32, f32)], baseline_y: f32) -> Option<(Path, Path)> {
    let first = *points.first()?;
    let mut stroke = Path::new();
    let mut fill = Path::new();

    stroke.move_to(first.0, first.1);
    fill.move_to(first.0, baseline_y);
    fill.line_to(first.0, first.1);

    if points.len() == 1 {
        stroke.line_to(first.0 + 1.0, first.1);
        fill.line_to(first.0 + 1.0, first.1);
        fill.line_to(first.0 + 1.0, baseline_y);
        fill.close();
        return Some((stroke, fill));
    }

    for pair in points.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let mid_x = (p0.0 + p1.0) * 0.5;
        let mid_y = (p0.1 + p1.1) * 0.5;
        stroke.quad_to(p0.0, p0.1, mid_x, mid_y);
        fill.quad_to(p0.0, p0.1, mid_x, mid_y);
    }

    let last = *points.last()?;
    stroke.line_to(last.0, last.1);
    fill.line_to(last.0, last.1);
    fill.line_to(last.0, baseline_y);
    fill.close();
    Some((stroke, fill))
}

fn draw_area_series(
    p: &mut cpui::Painter<'_>,
    points: &[(f32, f32)],
    baseline_y: f32,
    w: f32,
    h: f32,
    color: Color,
    fill_alpha: f32,
    stroke_width: f32,
) {
    if let Some((stroke, fill)) = build_smooth_paths(points, baseline_y) {
        let stops = [
            ColorStop::new(color.alpha(fill_alpha), 0.0),
            ColorStop::new(color.alpha(0.0), 1.0),
        ];
        p.fill_path_gradient(
            &fill,
            FillRule::NonZero,
            GradientShape::Linear(180.0),
            &stops,
            Rect::new(0.0, 0.0, w.max(1.0), h.max(1.0)),
        );
        p.stroke_path(
            &stroke,
            StrokeStyle::new(stroke_width).cap(LineCap::Round),
            color,
        );
    }
}

/// Clean Upload/Download live speed card with smooth dual area curves.
pub fn render_traffic_card(
    ui: &mut Ui<'_>,
    title: &str,
    history: &VecDeque<MetricPoint>,
    compact: bool,
    s: &Strings,
) {
    let latest = history.back().copied().unwrap_or_default();
    let peak_bps = history
        .iter()
        .map(|m| m.upload_bps.max(m.download_bps))
        .fold(0.0_f64, f64::max);
    let scale_max = peak_bps.max(64.0 * 1024.0); // floor at 64 KB/s so idle stays flat & calm

    let up_series: Vec<f32> = history
        .iter()
        .map(|m| (m.upload_bps / scale_max).clamp(0.0, 1.0) as f32)
        .collect();
    let down_series: Vec<f32> = history
        .iter()
        .map(|m| (m.download_bps / scale_max).clamp(0.0, 1.0) as f32)
        .collect();

    let pad = if compact { 12.0 } else { 16.0 };
    let height = if compact { 74.0 } else { 112.0 };
    let peak_label = format!("{} {}", s.chart_peak_prefix, format_speed(peak_bps));

    ui.card().w_fill().p(pad).gap(8).children(|ui| {
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text(title)
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD);
            ui.text(format!("↑ {}", format_speed(latest.upload_bps)))
                .text_sm()
                .text_color(rgb(UPLOAD_RGB));
            ui.text(format!("↓ {}", format_speed(latest.download_bps)))
                .text_sm()
                .text_color(rgb(DOWNLOAD_RGB));
            ui.spacer();
            if !compact {
                ui.text(peak_label).text_sm().muted();
            }
        });

        ui.canvas(Sizing::FILL, Sizing::Fixed(height))
            .paint(move |p| {
                let (w, h) = p.size();
                if w <= 1.0 || h <= 1.0 {
                    return;
                }
                let baseline = h - 4.0;
                let usable_h = (h - 12.0).max(1.0);
                let grid = p.theme().border.alpha(0.45);
                p.line((0.0, h * 0.5), (w, h * 0.5), 1.0, grid);
                p.line((0.0, baseline), (w, baseline), 1.0, grid);

                if down_series.is_empty() {
                    return;
                }

                let denom = down_series.len().saturating_sub(1).max(1) as f32;
                let to_pts = |vals: &[f32]| -> Vec<(f32, f32)> {
                    if vals.len() == 1 {
                        let y = baseline - vals[0] * usable_h;
                        return vec![(0.0, y), (w, y)];
                    }
                    vals.iter()
                        .enumerate()
                        .map(|(i, v)| ((i as f32 / denom) * w, baseline - v * usable_h))
                        .collect()
                };

                let down_pts = to_pts(&down_series);
                let up_pts = to_pts(&up_series);
                draw_area_series(p, &down_pts, baseline, w, h, rgb(DOWNLOAD_RGB), 0.24, 2.0);
                draw_area_series(p, &up_pts, baseline, w, h, rgb(UPLOAD_RGB), 0.20, 2.0);
            });
    });
}

/// Clean Ping & Packet Loss card with friendly quality badge + latency curve + loss burst bars.
pub fn render_quality_card(
    ui: &mut Ui<'_>,
    title: &str,
    history: &VecDeque<MetricPoint>,
    compact: bool,
    s: &Strings,
) {
    let latest_lat = history.iter().rev().find_map(|m| m.latency_ms);
    let latest_loss = history.iter().rev().find_map(|m| m.loss_pct);
    let (verdict, tone) = s.quality_verdict(latest_lat, latest_loss);
    let lat_rgb = match tone {
        QualityTone::Good => UPLOAD_RGB,
        QualityTone::Fair => AMBER_RGB,
        QualityTone::Poor => LOSS_RGB,
        QualityTone::Idle => (148, 163, 184),
    };
    let badge_tone = match tone {
        QualityTone::Good => Tone::Success,
        QualityTone::Fair => Tone::Warning,
        QualityTone::Poor => Tone::Danger,
        QualityTone::Idle => Tone::Neutral,
    };

    let peak_lat = history
        .iter()
        .filter_map(|m| m.latency_ms)
        .fold(0.0_f64, f64::max);
    let scale_max = (peak_lat * 1.15).max(50.0);

    let lat_series: Vec<Option<f32>> = history
        .iter()
        .map(|m| m.latency_ms.map(|v| (v / scale_max).clamp(0.0, 1.0) as f32))
        .collect();
    let loss_series: Vec<f32> = history
        .iter()
        .map(|m| (m.loss_pct.unwrap_or(0.0) / 20.0).clamp(0.0, 1.0) as f32)
        .collect();

    let pad = if compact { 12.0 } else { 16.0 };
    let height = if compact { 74.0 } else { 112.0 };
    let loss_val = latest_loss.unwrap_or(0.0);
    let loss_color = if loss_val >= 3.0 {
        rgb(LOSS_RGB)
    } else if loss_val >= 0.5 {
        rgb(AMBER_RGB)
    } else {
        ui.theme().muted_foreground
    };

    ui.card().w_fill().p(pad).gap(8).children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(title)
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD);
            ui.text(format_latency(latest_lat))
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD)
                .text_color(rgb(lat_rgb));
            ui.badge(verdict).tone(badge_tone);
            ui.spacer();
            ui.text(format!("{} {}", s.chart_loss_label, format_loss(latest_loss)))
                .text_sm()
                .text_color(loss_color);
        });

        ui.canvas(Sizing::FILL, Sizing::Fixed(height))
            .paint(move |p| {
                let (w, h) = p.size();
                if w <= 1.0 || h <= 1.0 {
                    return;
                }
                let baseline = h - 4.0;
                let usable_h = (h - 12.0).max(1.0);
                let grid = p.theme().border.alpha(0.45);
                p.line((0.0, h * 0.5), (w, h * 0.5), 1.0, grid);
                p.line((0.0, baseline), (w, baseline), 1.0, grid);

                let n = lat_series.len();
                if n == 0 {
                    return;
                }
                let denom = n.saturating_sub(1).max(1) as f32;
                let bar_w = (w / n.max(12) as f32 * 0.55).clamp(3.0, 10.0);

                // Draw packet-loss burst bars subtly rising from baseline.
                for (i, &loss_norm) in loss_series.iter().enumerate() {
                    if loss_norm <= 0.002 {
                        continue;
                    }
                    let x = (i as f32 / denom) * w - bar_w * 0.5;
                    let bh = (loss_norm * usable_h).max(3.0);
                    let bar_color = if loss_norm > 0.15 {
                        rgb(LOSS_RGB).alpha(0.55)
                    } else {
                        rgb(AMBER_RGB).alpha(0.50)
                    };
                    p.rounded(
                        Rect::new(x.clamp(0.0, (w - bar_w).max(0.0)), baseline - bh, bar_w, bh),
                        2.0,
                        bar_color,
                    );
                }

                // Draw smooth latency curve across available points.
                let mut pts: Vec<(f32, f32)> = lat_series
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        let norm = (*v)?;
                        Some(((i as f32 / denom) * w, baseline - norm * usable_h))
                    })
                    .collect();
                if pts.len() == 1 {
                    let only = pts[0];
                    pts = vec![(0.0, only.1), (w, only.1)];
                }
                if !pts.is_empty() {
                    draw_area_series(p, &pts, baseline, w, h, rgb(lat_rgb), 0.22, 2.2);
                }
            });
    });
}

/// Smooth gradient area chart for Speed Test throughput samples.
pub fn render_throughput_area(ui: &mut Ui<'_>, samples: &[SpeedtestSample]) {
    let max_val = samples
        .iter()
        .map(|s| s.mbps)
        .fold(1.0_f64, f64::max)
        .max(1.0);
    let values: Vec<f32> = samples
        .iter()
        .map(|s| (s.mbps / max_val).clamp(0.0, 1.0) as f32)
        .collect();

    ui.canvas(Sizing::FILL, Sizing::Fixed(128.0))
        .paint(move |p| {
            let (w, h) = p.size();
            if w <= 1.0 || h <= 1.0 || values.is_empty() {
                return;
            }
            let baseline = h - 6.0;
            let usable_h = (h - 16.0).max(1.0);
            let grid_color = p.theme().border.alpha(0.45);
            for frac in [0.25_f32, 0.5, 0.75] {
                let y = h * frac;
                p.line((0.0, y), (w, y), 1.0, grid_color);
            }
            let denom = values.len().saturating_sub(1).max(1) as f32;
            let pts: Vec<(f32, f32)> = if values.len() == 1 {
                let y = baseline - values[0] * usable_h;
                vec![(0.0, y), (w, y)]
            } else {
                values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| ((i as f32 / denom) * w, baseline - v * usable_h))
                    .collect()
            };
            let accent = rgb(ACCENT_CYAN);
            draw_area_series(p, &pts, baseline, w, h, accent, 0.28, 2.5);
            for pt in &pts {
                p.circle(*pt, 2.5, 2.5, accent);
            }
        });
}
