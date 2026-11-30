//! Shared visual primitives, refined vector iconography, and the VibeMux brand
//! mark for the conversation workspace.
use super::{C, mix};
use egui::{
    self, Color32, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, Ui,
    epaint::PathShape, vec2,
};

#[derive(Clone, Copy)]
pub enum Icon {
    Chat,
    Grid,
    Arrow,
    Settings,
    Refresh,
    Plus,
    SidebarToggle,
    Send,
    Close,
    Pulse,
    Folder,
    Search,
    Check,
    /// A small fan-out: one node on the left, two on the right.
    Share,
}

pub fn icon(ui: &mut Ui, kind: Icon, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    paint_icon(ui.painter(), rect.shrink(size * 0.11), kind, color);
}

fn paint_icon(painter: &Painter, rect: Rect, kind: Icon, color: Color32) {
    let stroke_w = (rect.width() * 0.11).clamp(1.35, 2.0);
    let stroke = Stroke::new(stroke_w, color);
    let p = |x: f32, y: f32| {
        egui::pos2(
            rect.left() + rect.width() * x,
            rect.top() + rect.height() * y,
        )
    };
    let cap = |pt: Pos2| painter.circle_filled(pt, stroke_w * 0.5, color);

    match kind {
        Icon::Chat => {
            // Rounded speech bubble with a clean lower-left pointer and message lines.
            let body = Rect::from_min_max(p(0.06, 0.10), p(0.94, 0.78));
            painter.rect_stroke(body, 3.5, stroke, egui::StrokeKind::Middle);
            painter.add(Shape::Path(PathShape::line(
                vec![p(0.22, 0.78), p(0.14, 0.94), p(0.40, 0.78)],
                stroke,
            )));
            painter.line_segment([p(0.26, 0.36), p(0.74, 0.36)], stroke);
            painter.line_segment([p(0.26, 0.55), p(0.58, 0.55)], stroke);
            for pt in [p(0.26, 0.36), p(0.74, 0.36), p(0.26, 0.55), p(0.58, 0.55)] {
                cap(pt);
            }
        }
        Icon::Grid => {
            let tile = rect.size() * 0.39;
            for x in [0.06, 0.55] {
                for y in [0.06, 0.55] {
                    painter.rect_stroke(
                        Rect::from_min_size(p(x, y), tile),
                        2.5,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
        Icon::Folder => {
            // Continuous rounded-corner folder silhouette with angled tab.
            let outline = vec![
                p(0.08, 0.24),
                p(0.08, 0.84),
                p(0.92, 0.84),
                p(0.92, 0.31),
                p(0.49, 0.31),
                p(0.40, 0.17),
                p(0.13, 0.17),
            ];
            painter.add(Shape::Path(PathShape::closed_line(outline, stroke)));
        }
        Icon::Arrow => {
            let tip = p(0.84, 0.16);
            let tail = p(0.18, 0.82);
            painter.line_segment([tail, tip], stroke);
            painter.add(Shape::Path(PathShape::line(
                vec![p(0.42, 0.16), tip, p(0.84, 0.58)],
                stroke,
            )));
            cap(tail);
            cap(p(0.42, 0.16));
            cap(p(0.84, 0.58));
        }
        Icon::Settings => {
            // Precision 8-tooth gear around a clean center hub.
            let center = rect.center();
            let outer_r = rect.width() * 0.44;
            let ring_r = rect.width() * 0.31;
            let hub_r = rect.width() * 0.14;
            painter.circle_stroke(center, ring_r, stroke);
            painter.circle_stroke(center, hub_r, stroke);
            for index in 0..8 {
                let angle = index as f32 * std::f32::consts::FRAC_PI_4;
                let dir = vec2(angle.cos(), angle.sin());
                let inner = center + dir * (ring_r * 0.98);
                let outer = center + dir * outer_r;
                painter.line_segment([inner, outer], Stroke::new(stroke_w * 1.25, color));
                painter.circle_filled(outer, stroke_w * 0.55, color);
            }
        }
        Icon::Share => {
            // One node fanning out to two: the shape of the collaboration flow.
            let radius = rect.width() * 0.11;
            let left = p(0.20, 0.50);
            let top = p(0.80, 0.22);
            let bottom = p(0.80, 0.78);
            painter.line_segment([left, top], stroke);
            painter.line_segment([left, bottom], stroke);
            painter.circle_filled(left, radius, color);
            painter.circle_filled(top, radius, color);
            painter.circle_filled(bottom, radius, color);
        }
        Icon::Refresh => {
            // True 280-degree circular arc with an optically aligned arrowhead.
            let center = rect.center();
            let radius = rect.width() * 0.38;
            let start = -std::f32::consts::FRAC_PI_4;
            let sweep = std::f32::consts::TAU * 0.78;
            let steps = 16usize;
            let arc: Vec<Pos2> = (0..=steps)
                .map(|step| {
                    let angle = start + sweep * (step as f32 / steps as f32);
                    center + vec2(angle.cos(), angle.sin()) * radius
                })
                .collect();
            let tip = arc[0];
            painter.add(Shape::Path(PathShape::line(arc, stroke)));
            painter.add(Shape::Path(PathShape::line(
                vec![
                    tip + vec2(-rect.width() * 0.22, 0.0),
                    tip,
                    tip + vec2(0.0, -rect.height() * 0.22),
                ],
                stroke,
            )));
        }
        Icon::Plus => {
            let pts = [p(0.5, 0.15), p(0.5, 0.85), p(0.15, 0.5), p(0.85, 0.5)];
            painter.line_segment([pts[0], pts[1]], stroke);
            painter.line_segment([pts[2], pts[3]], stroke);
            for pt in pts {
                cap(pt);
            }
        }
        Icon::SidebarToggle => {
            let frame = Rect::from_min_max(p(0.06, 0.12), p(0.94, 0.88));
            painter.rect_stroke(frame, 3.0, stroke, egui::StrokeKind::Inside);
            painter.line_segment([p(0.36, 0.14), p(0.36, 0.86)], stroke);
            let thin = Stroke::new((stroke_w * 0.8).max(1.1), color);
            painter.line_segment([p(0.15, 0.34), p(0.27, 0.34)], thin);
            painter.line_segment([p(0.15, 0.52), p(0.25, 0.52)], thin);
        }
        Icon::Send => {
            let tip = p(0.5, 0.16);
            let tail = p(0.5, 0.84);
            painter.line_segment([tail, tip], stroke);
            painter.add(Shape::Path(PathShape::line(
                vec![p(0.22, 0.44), tip, p(0.78, 0.44)],
                stroke,
            )));
            cap(tail);
            cap(p(0.22, 0.44));
            cap(p(0.78, 0.44));
        }
        Icon::Close => {
            let pts = [p(0.20, 0.20), p(0.80, 0.80), p(0.80, 0.20), p(0.20, 0.80)];
            painter.line_segment([pts[0], pts[1]], stroke);
            painter.line_segment([pts[2], pts[3]], stroke);
            for pt in pts {
                cap(pt);
            }
        }
        Icon::Pulse => {
            let points = vec![
                p(0.05, 0.58),
                p(0.28, 0.58),
                p(0.41, 0.20),
                p(0.57, 0.82),
                p(0.71, 0.46),
                p(0.79, 0.58),
                p(0.95, 0.58),
            ];
            painter.add(Shape::Path(PathShape::line(points.clone(), stroke)));
            cap(points[0]);
            cap(*points.last().unwrap_or(&points[0]));
        }
        Icon::Search => {
            let lens = p(0.43, 0.43);
            let radius = rect.width() * 0.29;
            painter.circle_stroke(lens, radius, stroke);
            let handle_start = lens + vec2(radius * 0.72, radius * 0.72);
            let handle_end = p(0.88, 0.88);
            painter.line_segment([handle_start, handle_end], stroke);
            cap(handle_end);
        }
        Icon::Check => {
            let pts = vec![p(0.16, 0.54), p(0.40, 0.78), p(0.86, 0.24)];
            painter.add(Shape::Path(PathShape::line(pts.clone(), stroke)));
            cap(pts[0]);
            cap(pts[2]);
        }
    }
}

/// Paints the unified VibeMux dual-lane converging "V" badge inside `rect`.
/// Matches `crates/vibemux_web/web/public/vibemux_icon.svg` and
/// `crates/vibemux_desktop/icon.rs`.
pub fn paint_brand_mark(painter: &Painter, rect: Rect, c: &C) {
    let radius = (rect.width() * 0.24).round().clamp(4.0, 12.0);
    let canvas = Color32::from_rgb(0x21, 0x1F, 0x1D);
    let rim = Color32::from_rgb(0x42, 0x3D, 0x38);
    painter.rect_filled(rect, radius, canvas);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, rim),
        egui::StrokeKind::Inside,
    );
    let scale = rect.width() / 64.0;
    let p = |x: f32, y: f32| egui::pos2(rect.left() + x * scale, rect.top() + y * scale);
    let outer_color = c.accent;
    let inner_color = Color32::from_rgb(0xFA, 0xF9, 0xF5);
    let node_color = Color32::from_rgb(0xF2, 0xB8, 0x7A);
    let outer_w = (8.7 * scale).max(2.0);
    let outer_pts = [p(14.5, 17.5), p(32.0, 48.0), p(49.5, 17.5)];
    painter.line_segment(
        [outer_pts[0], outer_pts[1]],
        Stroke::new(outer_w, outer_color),
    );
    painter.line_segment(
        [outer_pts[1], outer_pts[2]],
        Stroke::new(outer_w, outer_color),
    );
    for pt in outer_pts {
        painter.circle_filled(pt, outer_w * 0.5, outer_color);
    }
    let inner_w = (5.3 * scale).max(1.4);
    let inner_pts = [p(24.4, 17.5), p(32.0, 31.6), p(39.6, 17.5)];
    painter.line_segment(
        [inner_pts[0], inner_pts[1]],
        Stroke::new(inner_w, inner_color),
    );
    painter.line_segment(
        [inner_pts[1], inner_pts[2]],
        Stroke::new(inner_w, inner_color),
    );
    for pt in inner_pts {
        painter.circle_filled(pt, inner_w * 0.5, inner_color);
    }
    painter.circle_filled(p(32.0, 17.5), (2.4 * scale).max(1.0), node_color);
}

pub fn brand_mark(ui: &mut Ui, c: &C, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    paint_brand_mark(ui.painter(), rect, c);
    response
}

// The shared Claude-style radius scale, applied to every theme.
/// The message composer.
pub const COMPOSER_RADIUS: u8 = 20;
/// Buttons, navigation rows, and inputs.
pub const BUTTON_RADIUS: u8 = 10;
/// Cards, panels, windows, and menus.
pub const CARD_RADIUS: u8 = 14;
/// Filter chips, badges, and segmented choices: fully round ends. epaint
/// clamps a radius to half the shape's shorter side, so this is a pill.
pub const PILL_RADIUS: u8 = u8::MAX;

/// Fade `rect` from transparent at the top to `color` at the bottom.
pub fn paint_bottom_fade(painter: &Painter, rect: Rect, color: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.left_bottom(), color);
    mesh.colored_vertex(rect.right_bottom(), color);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(egui::Shape::mesh(mesh));
}
const ICON_BUTTON_SIZE: f32 = 30.0;
/// Height of a bordered action button, matched to `ICON_BUTTON_SIZE` so the
/// action row in the terminal tab lines up with the rest of the chrome.
const ACTION_BUTTON_HEIGHT: f32 = 28.0;
const ACCENT_BUTTON_HEIGHT: f32 = 32.0;
const SPARK_SHORT_RAY: f32 = 0.62;
const SPARK_INNER_GAP: f32 = 0.16;
const SPARK_STROKE: f32 = 0.2;

/// Eight rays of a generic spark, alternating long and short, starting at
/// `angle` radians. It is not a reproduction of any trademarked logo.
#[must_use]
pub fn spark_segments(center: Pos2, radius: f32, angle: f32) -> [(Pos2, Pos2); 8] {
    std::array::from_fn(|index| {
        let direction = angle + index as f32 * std::f32::consts::FRAC_PI_4;
        let unit = vec2(direction.cos(), direction.sin());
        let length = if index % 2 == 0 {
            radius
        } else {
            radius * SPARK_SHORT_RAY
        };
        (
            center + unit * radius * SPARK_INNER_GAP,
            center + unit * length,
        )
    })
}

pub fn paint_spark(painter: &Painter, center: Pos2, radius: f32, angle: f32, color: Color32) {
    let width = (radius * SPARK_STROKE).max(1.2);
    for (inner, outer) in spark_segments(center, radius, angle) {
        painter.line_segment([inner, outer], Stroke::new(width, color));
        painter.circle_filled(outer, width / 2.0, color);
    }
}

pub fn spark(ui: &mut Ui, color: Color32, size: f32, angle: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    paint_spark(ui.painter(), rect.center(), size / 2.0, angle, color);
    response
}

/// Accent ring for a keyboard-focused custom control (ADR 030 §2: focus rings
/// use the brand accent, which reaches 3:1 on every surface).
pub fn paint_focus_ring(ui: &Ui, response: &Response, radius: u8, c: &C) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            radius,
            Stroke::new(2.0, c.accent),
            egui::StrokeKind::Inside,
        );
    }
}

/// A square icon button with a tooltip and an explicit, stable `id`.
pub fn icon_button(ui: &mut Ui, c: &C, kind: Icon, tooltip: &str, id: egui::Id) -> Response {
    icon_button_active(ui, c, kind, tooltip, id, false)
}

/// A square icon button that visually highlights when `active` is true.
pub fn icon_button_active(
    ui: &mut Ui,
    c: &C,
    kind: Icon,
    tooltip: &str,
    id: egui::Id,
    active: bool,
) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ICON_BUTTON_SIZE, ICON_BUTTON_SIZE));
    let response = ui.interact(rect, id, Sense::click());
    if active {
        ui.painter().rect_filled(rect, BUTTON_RADIUS, c.accent_bg);
        ui.painter().rect_stroke(
            rect,
            BUTTON_RADIUS,
            Stroke::new(1.0, mix(&c.border, &c.accent, 0.45)),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, BUTTON_RADIUS, c.raised);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(6.0)));
    let glyph_color = if active {
        c.accent_text
    } else if response.hovered() {
        c.txt
    } else {
        c.muted
    };
    icon(&mut child, kind, glyph_color, 18.0);
    paint_focus_ring(ui, &response, BUTTON_RADIUS, c);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip));
    response.on_hover_text(tooltip)
}

fn shadow_color(c: &C) -> Color32 {
    if c.light {
        Color32::from_black_alpha(18)
    } else {
        Color32::from_black_alpha(64)
    }
}

pub fn composer_frame(c: &C) -> egui::Frame {
    egui::Frame::new()
        .fill(c.raised)
        .stroke(Stroke::new(1.0, c.border))
        .corner_radius(COMPOSER_RADIUS)
        .inner_margin(egui::Margin::symmetric(18, 14))
        .shadow(egui::Shadow {
            offset: [0, 2],
            blur: 12,
            spread: 0,
            color: shadow_color(c),
        })
}

pub fn nav_row(ui: &mut Ui, c: &C, label: &str, kind: Icon, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            BUTTON_RADIUS,
            if selected { c.accent_bg } else { c.raised },
        );
    }
    if selected {
        let bar = Rect::from_min_size(
            egui::pos2(rect.left() + 2.0, rect.top() + 8.0),
            vec2(3.0, rect.height() - 16.0),
        );
        ui.painter().rect_filled(bar, 2.0, c.accent);
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(10.0, 7.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    icon(
        &mut child,
        kind,
        if selected { c.accent } else { c.muted },
        19.0,
    );
    child.add_space(7.0);
    child.label(
        RichText::new(label)
            .size(14.0)
            .color(if selected { c.txt } else { c.muted }),
    );
    paint_focus_ring(ui, &response, BUTTON_RADIUS, c);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    response.clicked() || (response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
}

pub fn quiet_button(ui: &mut Ui, c: &C, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(13.0).color(c.muted))
            .frame(false)
            .corner_radius(BUTTON_RADIUS),
    )
}

/// A bordered action for controls that change real state (link, focus, unlink,
/// re-inspect). The default egui button borrows the platform chrome and reads as
/// a different product next to the quiet custom controls, so terminal actions
/// use this instead.
pub fn action_button(ui: &mut Ui, c: &C, label: &str, enabled: bool) -> Response {
    let button = egui::Button::new(RichText::new(label).size(13.0).color(c.txt))
        .fill(c.raised)
        .stroke(Stroke::new(1.0, c.border))
        .corner_radius(BUTTON_RADIUS)
        .min_size(vec2(0.0, ACTION_BUTTON_HEIGHT));
    let response = if enabled {
        ui.add(button)
    } else {
        ui.add_enabled(false, button)
    };
    paint_focus_ring(ui, &response, BUTTON_RADIUS, c);
    response
}

/// A clearly marked danger confirmation button (e.g. "Discard").
pub fn danger_button(ui: &mut Ui, c: &C, label: &str) -> Response {
    let fill = mix(&c.bg, &c.danger, 0.16);
    let stroke = mix(&c.border, &c.danger, 0.55);
    let response = ui.add(
        egui::Button::new(RichText::new(label).size(13.0).color(c.danger))
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(BUTTON_RADIUS)
            .min_size(vec2(0.0, ACTION_BUTTON_HEIGHT)),
    );
    paint_focus_ring(ui, &response, BUTTON_RADIUS, c);
    response
}

/// The one accent-filled action on a card, such as "Start VibeMux".
pub fn accent_button(ui: &mut Ui, c: &C, label: &str) -> Response {
    let text_color = if c.light { Color32::WHITE } else { c.bg };
    let response = ui.add(
        egui::Button::new(RichText::new(label).size(13.5).color(text_color))
            .fill(c.accent)
            .corner_radius(BUTTON_RADIUS)
            .min_size(vec2(0.0, ACCENT_BUTTON_HEIGHT)),
    );
    paint_focus_ring(ui, &response, BUTTON_RADIUS, c);
    response
}

/// Semantic pill badge with a subtle status tint and dot, harmonized with
/// `vibemux_web`'s `.state_pill`.
pub fn status(ui: &mut Ui, c: &C, state: &str) {
    let color = state_color(c, state);
    let fill = mix(&c.surf, &color, 0.14);
    egui::Frame::new()
        .fill(fill)
        .corner_radius(PILL_RADIUS)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (rect, _) = ui.allocate_exact_size(vec2(6.5, 6.5), Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.0, color);
                ui.label(
                    RichText::new(state_text(state))
                        .size(11.5)
                        .color(state_text_color(c, state)),
                );
            });
        });
}

pub fn state_color(c: &C, state: &str) -> Color32 {
    match state {
        "done" | "succeeded" => c.ok,
        "blocked" | "input_required" => c.warn,
        "failed" => c.danger,
        "in_progress" | "running" => c.accent,
        _ => c.muted,
    }
}
/// Text color for a state label; accent states use the readable accent.
pub fn state_text_color(c: &C, state: &str) -> Color32 {
    match state {
        "in_progress" | "running" => c.accent_text,
        _ => state_color(c, state),
    }
}
pub fn state_text(state: &str) -> String {
    match state {
        "in_progress" => "In progress".into(),
        "done" => "Completed".into(),
        "open" => "Open".into(),
        "input_required" => "Needs input".into(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().to_string() + chars.as_str())
                .unwrap_or_else(|| "Unknown".into())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spark_has_eight_rays_alternating_long_and_short() {
        let center = egui::pos2(50.0, 50.0);
        let segments = spark_segments(center, 10.0, 0.0);
        assert_eq!(segments.len(), 8);
        for (index, (inner, outer)) in segments.iter().enumerate() {
            let expected = if index % 2 == 0 {
                10.0
            } else {
                10.0 * SPARK_SHORT_RAY
            };
            assert!((outer.distance(center) - expected).abs() < 1e-3);
            assert!((inner.distance(center) - 10.0 * SPARK_INNER_GAP).abs() < 1e-3);
        }
        let rotated = spark_segments(center, 10.0, std::f32::consts::FRAC_PI_2);
        assert!((rotated[0].1.y - 60.0).abs() < 1e-3);
    }
}
