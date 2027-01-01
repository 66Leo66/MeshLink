use crate::i18n::Strings;
use crate::state::{AppState, QuickCheckOutcome};
use crate::theme::ACCENT_CYAN;
use crate::ui::rgb;
use cpui::{Font, LineCap, Path, Sizing, StrokeStyle, Ui};
use meshlink_core::{NodeInfo, QuickCheckReport};

pub(super) fn result(ui: &mut Ui<'_>, state: &AppState, node: &NodeInfo, s: &Strings) {
    if state.quick_in_flight.as_deref() == Some(&node.id) {
        notice_row(
            ui,
            s.tr("正在快速测试…", "Running quick check…"),
            false,
            true,
        );
        return;
    }
    let Some(outcome) = state.quick_result(node) else {
        return;
    };
    match outcome {
        QuickCheckOutcome::Measured(report) => {
            let elapsed = state.quick_records[&node.id].finished.elapsed();
            measured(ui, report, s, elapsed.as_secs());
        }
        QuickCheckOutcome::Busy => notice_row(
            ui,
            s.tr(
                "当前有快速测试正在进行，请稍后再试。",
                "A quick check is already running. Try again shortly.",
            ),
            false,
            false,
        ),
        QuickCheckOutcome::Cooldown => notice_row(
            ui,
            s.tr(
                "刚完成一次测试，请稍候再试。",
                "Just checked — wait a moment before trying again.",
            ),
            false,
            false,
        ),
        QuickCheckOutcome::Unavailable => notice_row(
            ui,
            s.tr(
                "对方当前无法进行快速测试。",
                "Quick check isn’t available for this peer right now.",
            ),
            false,
            false,
        ),
        QuickCheckOutcome::Failed => notice_row(
            ui,
            s.tr(
                "快速测试未完成，请稍后重试。",
                "Quick check didn’t finish. Try again shortly.",
            ),
            true,
            false,
        ),
    }
}

fn notice_row(ui: &mut Ui<'_>, text: &str, danger: bool, spinner: bool) {
    let t = ui.theme();
    let color = if danger { t.danger } else { t.muted_foreground };
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        if spinner {
            ui.spinner();
        }
        ui.text(text).text_sm().text_color(color).w_fill();
    });
}

fn measured(ui: &mut Ui<'_>, report: &QuickCheckReport, s: &Strings, age_secs: u64) {
    let upload = report
        .upload
        .as_ref()
        .map(|tp| format_throughput(tp.mbps()))
        .unwrap_or_else(|| "—".to_string());
    let download = report
        .download
        .as_ref()
        .map(|tp| format_throughput(tp.mbps()))
        .unwrap_or_else(|| "—".to_string());
    let near_limit = report.upload.as_ref().is_some_and(|tp| tp.near_limit())
        || report.download.as_ref().is_some_and(|tp| tp.near_limit());
    let samples: Vec<f64> = report
        .rtt_ms
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    let (avg, jitter) = latency_stats(&samples);
    let (lo, hi) = sample_bounds(&samples);
    let latency_text = avg.map(format_ms).unwrap_or_else(|| "—".to_string());
    let jitter_text = jitter.map(format_ms).unwrap_or_else(|| "—".to_string());
    let age = if age_secs < 60 {
        s.tr("刚刚", "Just now").to_string()
    } else if s.is_zh {
        format!("{} 分钟前", age_secs / 60)
    } else {
        format!("{} min ago", age_secs / 60)
    };

    ui.card().w_fill().p(12).gap(8).children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(s.tr("快速测试结果", "Quick check result"))
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD);
            ui.spacer();
            ui.text(&age).text_sm().muted();
        });
        ui.row().w_fill().gap(12).children(|ui| {
            metric(ui, s.tr("发送", "Send"), upload);
            metric(ui, s.tr("接收", "Receive"), download);
            metric(ui, s.tr("平均往返延迟", "Mean RTT"), latency_text);
            metric(ui, s.stat_jitter, jitter_text);
        });
        if near_limit {
            ui.text(s.tr(
                "接近快测上限（125 Mbps），实际带宽可能更高。",
                "Near the 125 Mbps test limit. Actual capacity may be higher.",
            ))
            .text_sm()
            .muted();
        }
        if samples.is_empty() {
            ui.text(s.tr("未测得延迟样本", "No latency samples"))
                .text_sm()
                .muted();
        } else {
            latency_chart(ui, &samples, lo, hi, s);
        }
    });
}

fn metric(ui: &mut Ui<'_>, label: &str, value: String) {
    ui.column().w_fill().gap(2).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.text(value)
            .text_size(16)
            .font_semibold()
            .tabular_nums(true);
    });
}

fn format_throughput(mbps: f64) -> String {
    if !mbps.is_finite() {
        return "—".to_string();
    }
    let value = mbps.max(0.0);
    let mut text = format!("{value:.2}");
    if text.ends_with('0') {
        text.pop();
    }
    format!("{text} Mbps")
}

fn latency_stats(samples: &[f64]) -> (Option<f64>, Option<f64>) {
    if samples.is_empty() {
        return (None, None);
    }
    let avg = samples.iter().sum::<f64>() / samples.len() as f64;
    let jitter = (samples.len() >= 2).then(|| {
        let total: f64 = samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .sum();
        total / (samples.len() - 1) as f64
    });
    (Some(avg), jitter)
}

fn format_ms(v: f64) -> String {
    if v < 1.0 {
        format!("{v:.2} ms")
    } else {
        format!("{v:.1} ms")
    }
}

fn tick_text(v: f64) -> String {
    if v < 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    }
}

fn sample_bounds(samples: &[f64]) -> (f64, f64) {
    let Some(&first) = samples.first() else {
        return (0.0, 1.0);
    };
    let (mut min_v, mut max_v) = (first, first);
    for &v in samples.iter().skip(1) {
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let span = (max_v - min_v).max(1.0);
    let lo = (min_v - span * 0.25).max(0.0);
    let hi = (max_v + span * 0.25).max(lo + 1.0);
    (lo, hi)
}

fn latency_chart(ui: &mut Ui<'_>, samples: &[f64], lo: f64, hi: f64, s: &Strings) {
    let aria = format!(
        "{}: {} – {} ms",
        s.tr("延迟样本", "Latency samples"),
        tick_text(lo),
        tick_text(hi)
    );
    let values = samples.to_vec();
    let accent = rgb(ACCENT_CYAN);
    ui.canvas(Sizing::FILL, Sizing::Fixed(68.0))
        .aria_label(aria)
        .paint(move |p| {
            let (w, h) = p.size();
            if w <= 1.0 || h <= 1.0 {
                return;
            }
            let grid = p.theme().border.alpha(0.55);
            let muted = p.theme().muted_foreground;
            let left = 46.0_f32;
            let right = 4.0_f32;
            let top = 7.0_f32;
            let bottom = 7.0_f32;
            let plot_w = (w - left - right).max(1.0);
            let plot_h = (h - top - bottom).max(1.0);
            let base_y = top + plot_h;
            let label_font = Font::ui(10.0);
            let mid = (lo + hi) * 0.5;
            for (frac, val) in [(0.0_f32, hi), (0.5, mid), (1.0, lo)] {
                let y = top + frac * plot_h;
                p.line((left, y), (w - right, y), 1.0, grid);
                let label = format!("{} ms", tick_text(val));
                let label_w = p.measure(label_font, &label);
                let label_y = (y - 5.5).clamp(0.0, (h - 12.0).max(0.0));
                p.text(
                    label_font,
                    ((left - 6.0 - label_w).max(0.0), label_y),
                    label,
                    muted,
                );
            }
            if values.is_empty() {
                return;
            }
            let denom = values.len().saturating_sub(1).max(1) as f32;
            let mut pts: Vec<(f32, f32)> = values
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let x = if values.len() == 1 {
                        left + plot_w * 0.5
                    } else {
                        left + (i as f32 / denom) * plot_w
                    };
                    let norm = ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
                    (x, base_y - norm * plot_h)
                })
                .collect();
            if pts.len() == 1 {
                let only = pts[0];
                pts.push((only.0 + 1.0, only.1));
            }
            let mut path = Path::new();
            path.move_to(pts[0].0, pts[0].1);
            for &pt in &pts[1..] {
                path.line_to(pt.0, pt.1);
            }
            p.stroke_path(&path, StrokeStyle::new(2.0).cap(LineCap::Round), accent);
            if values.len() <= 32 {
                for &pt in &pts[..values.len().min(pts.len())] {
                    p.circle(pt, 2.0, 2.0, accent);
                }
            }
        });
}
