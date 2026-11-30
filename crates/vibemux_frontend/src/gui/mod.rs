#![forbid(unsafe_code)]
//! egui-based Supervisor Chat shell. The coordinator conversation is the
//! default view; probe-backed agent details and task detail windows remain
//! separate, read-only surfaces.

mod ask_state;
mod ask_view;
mod chat;
mod collaboration;
mod composer;
mod console;
mod daemon_card;
mod design;
mod diagnostics;
mod egui_notifier;
mod folders;
mod quick_switcher;
mod section_page;
mod settings;
mod shortcuts;
mod sidebar;
mod supervisor_app;
mod supervisor_state;
mod task_detail;
mod task_labels;
mod theme;
mod typography;
mod welcome;

pub use ask_state::AskState;
pub use ask_view::{AskAvailability, AskEntry, SetupJob};
pub use chat::wrapped_label as render_wrapped_label;
pub use console::{ConsoleData, ConsoleSection, WorkspaceLoad};
pub use daemon_card::DaemonJob;
pub(crate) use egui_notifier::EguiNotifier;
pub use settings::SettingsSection;
pub use supervisor_app::SupervisorApp as VibeMuxApp;
pub use supervisor_state::{
    ComposerTarget, MainPage, NewTaskOutcome, SupervisorUiState, TaskDetailSelection,
    TaskDetailTab, TaskFilter,
};
pub use theme::apply_theme;

use std::sync::OnceLock;

use eframe::egui::{Color32, ViewportBuilder};

/// Shared palette-derived colors plus helper conversions. Rebuilt each
/// frame from the active `ThemePalette`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct C {
    pub bg: Color32,
    /// Mid surface (Primer "canvas subtle"): sidebar and box headers.
    pub surf: Color32,
    pub raised: Color32,
    pub border: Color32,
    pub txt: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    /// Accent for text: `accent` blended toward `txt` until it reaches 4.5:1
    /// on `bg`, `surf`, and `raised` (ADR 030 §2).
    pub accent_text: Color32,
    pub accent_bg: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub danger: Color32,
    /// True for light palettes (canvas luminance above 0.5).
    pub light: bool,
}

pub(crate) fn pal(p: &crate::theme::ThemePalette) -> C {
    let bg = hex(&p.bg);
    let accent = hex(&p.accent);
    let channel = |field: &str| p.rgb(field).unwrap_or((0, 0, 0));
    let accent_text = crate::theme::contrast::readable_text_color(
        channel("accent"),
        &[channel("bg"), channel("surface"), channel("surface_alt")],
        channel("text_primary"),
        crate::theme::contrast::TEXT_CONTRAST_MINIMUM,
    );
    C {
        bg,
        surf: hex(&p.surface),
        raised: hex(&p.surface_alt),
        border: hex(&p.border),
        txt: hex(&p.text_primary),
        muted: hex(&p.text_muted),
        faint: hex(&p.text_muted),
        accent,
        accent_text: Color32::from_rgb(accent_text.0, accent_text.1, accent_text.2),
        accent_bg: mix(&bg, &accent, 0.17),
        ok: hex(&p.success),
        warn: hex(&p.warning),
        danger: hex(&p.danger),
        light: p.is_light(),
    }
}

pub(crate) fn hex(s: &str) -> Color32 {
    match crate::theme::parse_hex_rgb(s) {
        Some((r, g, b)) => Color32::from_rgb(r, g, b),
        None => Color32::BLACK,
    }
}

/// Linear blend `t` of `b` over `a` (both opaque, straight alpha).
pub(crate) fn mix(a: &Color32, b: &Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Cached resolved colors per built-in theme, avoiding per-frame hex parsing
/// and WCAG contrast searches across the main window, task windows, and
/// settings theme cards.
pub(crate) fn cached_colors(theme: crate::theme::ThemeId) -> C {
    static CACHE: OnceLock<[(crate::theme::ThemeId, C); crate::theme::ThemeId::ALL.len()]> =
        OnceLock::new();
    let table = CACHE.get_or_init(|| {
        crate::theme::ThemeId::ALL.map(|id| (id, pal(&crate::theme::palette_for(id))))
    });
    table
        .iter()
        .find_map(|(id, colors)| (*id == theme).then_some(*colors))
        .unwrap_or_else(|| pal(&crate::theme::palette_for(theme)))
}

#[cfg(not(target_os = "macos"))]
fn window_icon() -> eframe::egui::IconData {
    const SIZE: usize = 64;
    const SS: usize = 2;
    let clamp01 = |v: f32| v.clamp(0.0, 1.0);
    let smooth = |e0: f32, e1: f32, x: f32| {
        let t = clamp01((x - e0) / (e1 - e0));
        t * t * (3.0 - 2.0 * t)
    };
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    let sd_seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| {
        let (pax, pay, bax, bay) = (px - ax, py - ay, bx - ax, by - ay);
        let h = clamp01((pax * bax + pay * bay) / (bax * bax + bay * bay));
        (pax - bax * h).hypot(pay - bay * h)
    };
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let mut sum = [0.0f32; 3];
            let mut alpha_sum = 0.0f32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
                    let qx = (x - 32.0).abs() - 16.5;
                    let qy = (y - 32.0).abs() - 16.5;
                    let d_box = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - 15.5;
                    let cov = 1.0 - smooth(-0.45, 0.45, d_box);
                    if cov <= 0.001 {
                        continue;
                    }
                    let t_bg = clamp01(((x - 6.0) * 0.45 + (y - 4.0) * 0.85) / 68.0);
                    let mut rgb = lerp3([47.0, 44.0, 40.0], [21.0, 19.5, 18.0], t_bg);
                    let glow = (-(((x - 32.0) * 0.9).powi(2) + ((y - 34.0) * 1.05).powi(2))
                        / (2.0 * 18.5 * 18.5))
                        .exp();
                    rgb = lerp3(rgb, [217.0, 119.0, 87.0], 0.22 * glow);
                    let d_outer = sd_seg(x, y, 14.5, 17.5, 32.0, 48.0)
                        .min(sd_seg(x, y, 49.5, 17.5, 32.0, 48.0))
                        - 4.35;
                    let a_outer = 1.0 - smooth(-0.55, 0.55, d_outer);
                    if a_outer > 0.0 {
                        let v_col = lerp3(
                            [242.0, 152.0, 114.0],
                            [201.0, 96.0, 62.0],
                            clamp01((y - 13.0) / 39.0),
                        );
                        rgb = lerp3(rgb, v_col, a_outer);
                    }
                    let d_inner = sd_seg(x, y, 24.4, 17.5, 32.0, 31.6)
                        .min(sd_seg(x, y, 39.6, 17.5, 32.0, 31.6))
                        - 2.65;
                    let a_inner = 1.0 - smooth(-0.55, 0.55, d_inner);
                    if a_inner > 0.0 {
                        rgb = lerp3(rgb, [250.0, 249.0, 245.0], a_inner);
                    }
                    let a_node = 1.0 - smooth(-0.55, 0.55, (x - 32.0).hypot(y - 17.5) - 2.35);
                    if a_node > 0.0 {
                        rgb = lerp3(rgb, [242.0, 184.0, 122.0], a_node);
                    }
                    for ch in 0..3 {
                        sum[ch] += rgb[ch] * cov;
                    }
                    alpha_sum += cov;
                }
            }
            let n = (SS * SS) as f32;
            let a = alpha_sum / n;
            if a <= 1e-4 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                rgba.extend_from_slice(&[
                    (sum[0] / alpha_sum).round().clamp(0.0, 255.0) as u8,
                    (sum[1] / alpha_sum).round().clamp(0.0, 255.0) as u8,
                    (sum[2] / alpha_sum).round().clamp(0.0, 255.0) as u8,
                    (a * 255.0).round().clamp(0.0, 255.0) as u8,
                ]);
            }
        }
    }
    eframe::egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

/// Run the GUI shell with a pre-built view model + persisted config.
pub fn run_gui(
    vm: crate::view_model::ViewModel,
    config: crate::theme::serialize::UserConfig,
) -> eframe::Result<()> {
    let title = "VibeMux Central Console".to_string();
    let viewport = ViewportBuilder::default()
        .with_title(&title)
        .with_inner_size([
            config.window_size.width as f32,
            config.window_size.height as f32,
        ])
        .with_min_inner_size([960.0, 600.0]);
    // Preserve the app bundle's multi-resolution Dock icon on macOS.
    #[cfg(target_os = "macos")]
    let viewport = viewport.with_icon(eframe::egui::IconData::default());
    #[cfg(not(target_os = "macos"))]
    let viewport = viewport.with_icon(window_icon());
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        &title,
        options,
        Box::new(|cc| {
            let app = VibeMuxApp::new(cc, vm, config);
            Ok(Box::new(crate::live_app::LiveApp::new(
                app,
                cc.egui_ctx.clone(),
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use crate::theme::{
        all_palettes,
        contrast::{TEXT_CONTRAST_MINIMUM, contrast_ratio},
    };

    fn rgb(color: eframe::egui::Color32) -> (u8, u8, u8) {
        (color.r(), color.g(), color.b())
    }

    #[test]
    fn accent_text_is_readable_on_every_surface_of_every_palette() {
        for palette in all_palettes() {
            let colors = super::pal(&palette);
            for surface in [colors.bg, colors.surf, colors.raised] {
                assert!(
                    contrast_ratio(rgb(colors.accent_text), rgb(surface)) >= TEXT_CONTRAST_MINIMUM,
                    "{}",
                    palette.name
                );
            }
            assert_eq!(colors.light, palette.is_light());
        }
    }
}
