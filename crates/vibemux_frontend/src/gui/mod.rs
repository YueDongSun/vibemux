#![forbid(unsafe_code)]
//! egui-based Supervisor Chat shell. The coordinator conversation is the
//! default view; probe-backed agent details and task detail windows remain
//! separate, read-only surfaces.

mod ask_state;
mod ask_view;
mod chat;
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
    const OUTER_V: [(f32, f32); 7] = [
        (11.5, 16.0),
        (20.5, 16.0),
        (32.0, 39.5),
        (43.5, 16.0),
        (52.5, 16.0),
        (35.4, 50.0),
        (28.6, 50.0),
    ];
    const INNER_V: [(f32, f32); 7] = [
        (23.5, 16.0),
        (29.4, 16.0),
        (32.0, 21.8),
        (34.6, 16.0),
        (40.5, 16.0),
        (34.2, 29.2),
        (29.8, 29.2),
    ];
    let inside_poly = |x: f32, y: f32, verts: &[(f32, f32)]| -> bool {
        let mut inside = false;
        for i in 0..verts.len() {
            let (x1, y1) = verts[i];
            let (x2, y2) = verts[(i + 1) % verts.len()];
            if (y1 > y) != (y2 > y) && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1 {
                inside = !inside;
            }
        }
        inside
    };
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let mut sum = [0.0f32; 3];
            let mut hits = 0u32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
                    let cx = x.clamp(16.0, 48.0);
                    let cy = y.clamp(16.0, 48.0);
                    if (x - cx).powi(2) + (y - cy).powi(2) > 256.0 {
                        continue;
                    }
                    hits += 1;
                    let rgb = if inside_poly(x, y, &OUTER_V) {
                        [24.0, 23.0, 21.0]
                    } else if inside_poly(x, y, &INNER_V) {
                        [250.0, 249.0, 245.0]
                    } else {
                        let t = (((x - 8.0) * 48.0 + (y - 4.0) * 56.0) / 5440.0).clamp(0.0, 1.0);
                        [
                            223.0 + (168.0 - 223.0) * t,
                            123.0 + (76.0 - 123.0) * t,
                            87.0 + (46.0 - 87.0) * t,
                        ]
                    };
                    for ch in 0..3 {
                        sum[ch] += rgb[ch];
                    }
                }
            }
            if hits == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let d = hits as f32;
                let a = (d / (SS * SS) as f32 * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba.extend_from_slice(&[
                    (sum[0] / d).round().clamp(0.0, 255.0) as u8,
                    (sum[1] / d).round().clamp(0.0, 255.0) as u8,
                    (sum[2] / d).round().clamp(0.0, 255.0) as u8,
                    a,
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
