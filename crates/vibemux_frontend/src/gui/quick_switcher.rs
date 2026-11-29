#![forbid(unsafe_code)]
//! The `Ctrl+K` quick switcher popup (ADR 030 §5). Ranking lives in
//! `crate::quick_search`; this file draws the popup and reads its keys.

use eframe::egui::{self, Key, Modifiers, RichText, Sense, Stroke, vec2};

use crate::quick_search::{SearchEntry, SearchTarget, rank};

use super::{
    C,
    design::{self, Icon},
};

const MODAL_ID: &str = "quick_switcher";
const QUERY_FIELD_ID: &str = "quick_switcher_query";
const POPUP_WIDTH: f32 = 480.0;
const RESULT_ROW_HEIGHT: f32 = 34.0;

#[derive(Debug, Default)]
pub struct QuickSwitcherState {
    pub open: bool,
    pub query: String,
    /// Index into the ranked results.
    pub selected: usize,
}

impl QuickSwitcherState {
    /// Opens with an empty query and the first result selected.
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// Draws the open switcher and returns the entry the operator picked with
/// `Enter` or a click. `Up`/`Down` move the selection and `Esc` closes.
pub fn show(
    ctx: &egui::Context,
    colors: &C,
    state: &mut QuickSwitcherState,
    entries: &[SearchEntry],
) -> Option<SearchTarget> {
    let results = rank(entries, &state.query);
    // Consumed before the query field sees them.
    let (down, up, enter, escape) = ctx.input_mut(|input| {
        (
            input.consume_key(Modifiers::NONE, Key::ArrowDown),
            input.consume_key(Modifiers::NONE, Key::ArrowUp),
            input.consume_key(Modifiers::NONE, Key::Enter),
            input.consume_key(Modifiers::NONE, Key::Escape),
        )
    });
    if escape {
        state.close();
        return None;
    }
    if !results.is_empty() {
        let count = results.len();
        if down {
            state.selected = (state.selected + 1) % count;
        }
        if up {
            state.selected = (state.selected + count - 1) % count;
        }
        state.selected = state.selected.min(count - 1);
    }
    let mut picked = enter
        .then(|| {
            results
                .get(state.selected)
                .map(|entry| entry.target.clone())
        })
        .flatten();
    let modal = egui::Modal::new(egui::Id::new(MODAL_ID))
        .frame(
            egui::Frame::new()
                .fill(colors.raised)
                .stroke(Stroke::new(1.0, colors.border))
                .corner_radius(design::CARD_RADIUS)
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.set_width(POPUP_WIDTH);
            egui::Frame::new()
                .fill(colors.surf)
                .stroke(Stroke::new(1.0, colors.border))
                .corner_radius(design::BUTTON_RADIUS)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        design::icon(ui, Icon::Search, colors.muted, 16.0);
                        ui.add_space(4.0);
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut state.query)
                                .id(egui::Id::new(QUERY_FIELD_ID))
                                .hint_text("Search tasks, actions, and agents…")
                                .frame(egui::Frame::NONE)
                                .desired_width(f32::INFINITY),
                        );
                        if !field.has_focus() {
                            field.request_focus();
                        }
                        if field.changed() {
                            state.selected = 0;
                        }
                    });
                });
            ui.add_space(10.0);
            if results.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("No matching tasks, actions, or agents.")
                        .size(13.0)
                        .color(colors.muted),
                );
                ui.add_space(6.0);
            }
            for (index, entry) in results.iter().enumerate() {
                let active = index == state.selected;
                let (rect, response) = ui.allocate_exact_size(
                    vec2(ui.available_width(), RESULT_ROW_HEIGHT),
                    Sense::click(),
                );
                if active || response.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        design::BUTTON_RADIUS,
                        if active {
                            colors.accent_bg
                        } else {
                            colors.surf
                        },
                    );
                }
                let mut row_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.shrink2(vec2(10.0, 4.0)))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                row_ui.add(
                    egui::Label::new(RichText::new(&entry.label).size(13.5).color(if active {
                        colors.accent_text
                    } else {
                        colors.txt
                    }))
                    .truncate(),
                );
                row_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&entry.detail).size(11.0).color(colors.muted),
                        )
                        .truncate(),
                    );
                });
                if response.hovered() {
                    state.selected = index;
                }
                if response.clicked() {
                    picked = Some(entry.target.clone());
                }
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new("↑↓ navigate · Enter open · Esc close")
                    .size(11.0)
                    .color(colors.faint),
            );
        });
    if picked.is_some() || modal.should_close() {
        state.close();
    }
    picked
}
