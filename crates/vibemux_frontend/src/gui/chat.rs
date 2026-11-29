#![forbid(unsafe_code)]
//! Conversation-first task activity.
use super::{
    C,
    design::{self, Icon},
    supervisor_state::{SupervisorUiState, TaskFilter, UiActionQueue},
    task_labels, typography,
};
use crate::supervisor_model::{SnapshotMode, SupervisorAction, SupervisorSnapshot, TaskView};
use egui::{self, RichText, Ui, ViewportCommand, ViewportId};

pub const CONTENT_WIDTH: f32 = 720.0;
const FADE_HEIGHT: f32 = 28.0;
const BOTTOM_PADDING: f32 = 48.0;

/// Filter chips for the task list, each showing how many tasks it holds.
///
/// The counts are what make the filter safe to offer: a task can never be
/// hidden without the reader being able to see exactly where it went.
fn filter_chips(ui: &mut Ui, c: &C, snapshot: &SupervisorSnapshot, state: &mut SupervisorUiState) {
    let current = state.task_filter();
    let count = |filter: TaskFilter| {
        snapshot
            .tasks
            .iter()
            .filter(|task| filter.matches(&task.state))
            .count()
    };
    ui.horizontal_wrapped(|ui| {
        for filter in TaskFilter::ALL {
            let selected = current == filter;
            let total = count(filter);
            let text = RichText::new(format!("{} {total}", filter.label()))
                .size(12.0)
                .color(if selected { c.accent_text } else { c.muted });
            let response = ui.add(
                egui::Button::new(text)
                    .fill(if selected { c.accent_bg } else { c.surf })
                    .stroke(egui::Stroke::new(
                        1.0,
                        if selected { c.accent } else { c.border },
                    ))
                    .corner_radius(design::PILL_RADIUS)
                    .min_size(egui::vec2(0.0, 26.0)),
            );
            design::paint_focus_ring(ui, &response, design::PILL_RADIUS, c);
            if response.clicked() {
                state.set_task_filter(filter);
            }
        }
    });
}

/// The conversation: the workspace's task activity, then `tail` (this
/// window's Asks) when there is one. With a tail the view follows new text at
/// the bottom, and an empty workspace shows the tail alone.
pub fn render_conversation(
    ui: &mut Ui,
    ctx: &egui::Context,
    c: &C,
    snapshot: &SupervisorSnapshot,
    state: &mut SupervisorUiState,
    actions: &UiActionQueue,
    tail: Option<&mut dyn FnMut(&mut Ui)>,
) {
    let following = tail.is_some();
    let output = egui::ScrollArea::vertical()
        .id_salt("coordinator_conversation")
        .auto_shrink([false, false])
        .stick_to_bottom(following)
        .show(ui, |ui| {
            content_column(ui, |ui| {
                ui.add_space(28.0);
                let tasks_shown = !following || !snapshot.tasks.is_empty();
                if tasks_shown {
                    task_section(ui, ctx, c, snapshot, state, actions);
                }
                if let Some(tail) = tail {
                    if tasks_shown {
                        ui.add_space(28.0);
                    }
                    tail(ui);
                }
                ui.add_space(BOTTOM_PADDING);
            });
        });
    let viewport = output.inner_rect;
    let more_below = output.state.offset.y + viewport.height() < output.content_size.y - 1.0;
    if more_below {
        let fade = egui::Rect::from_min_max(
            egui::pos2(viewport.left(), viewport.bottom() - FADE_HEIGHT),
            viewport.max,
        );
        design::paint_bottom_fade(ui.painter(), fade, c.bg);
    }
}

fn task_section(
    ui: &mut Ui,
    ctx: &egui::Context,
    c: &C,
    snapshot: &SupervisorSnapshot,
    state: &mut SupervisorUiState,
    actions: &UiActionQueue,
) {
    ui.horizontal(|ui| {
        design::spark(ui, c.accent, 26.0, 0.0);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new("Workspace updates")
                    .size(15.0)
                    .strong()
                    .color(c.txt),
            );
            ui.label(
                RichText::new("Task activity · reported by the daemon")
                    .size(12.0)
                    .color(c.muted),
            );
        });
        if snapshot.mode == SnapshotMode::Demo {
            demo_badge(ui, c);
        }
    });
    ui.add_space(22.0);
    ui.label(
        RichText::new(format!("{} tasks in this workspace", snapshot.tasks.len()))
            .font(typography::display_font(ui.ctx(), typography::TITLE_SIZE))
            .color(c.txt),
    );
    ui.add_space(6.0);
    ui.label(
        RichText::new("Open a task to follow its execution. The conversation stays here.")
            .size(13.0)
            .color(c.muted),
    );
    ui.add_space(14.0);
    if !snapshot.tasks.is_empty() {
        filter_chips(ui, c, snapshot, state);
        ui.add_space(12.0);
    }
    let filter = state.task_filter();
    let visible: Vec<&TaskView> = snapshot
        .tasks
        .iter()
        .filter(|task| filter.matches(&task.state))
        .collect();
    if visible.is_empty() {
        ui.label(
            RichText::new(format!(
                "No tasks match “{}”. Choose another filter to see the rest.",
                filter.label()
            ))
            .size(13.0)
            .color(c.muted),
        );
    }
    for task in visible {
        task_row(ui, ctx, c, snapshot, task, state, actions);
        ui.add_space(4.0);
    }
    if let Some(cursor) = snapshot.next_cursor.as_ref() {
        ui.add_space(12.0);
        if design::quiet_button(ui, c, "Load more tasks").clicked() {
            actions.enqueue(SupervisorAction::LoadMoreTasks {
                cursor: cursor.clone(),
            });
        }
    }
}

fn task_row(
    ui: &mut Ui,
    ctx: &egui::Context,
    c: &C,
    snapshot: &SupervisorSnapshot,
    task: &TaskView,
    state: &mut SupervisorUiState,
    actions: &UiActionQueue,
) {
    let selected = state.details_open() && state.selected_task_id() == Some(task.task_id.as_str());
    let background = ui.painter().add(egui::Shape::Noop);
    let inner = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            task_row_contents(ui, ctx, c, snapshot, task, state, actions);
        });
    let rect = inner.response.rect;
    let hovered = ui.rect_contains_pointer(rect);
    let (fill, stroke) = if selected {
        (
            super::mix(&c.raised, &c.accent, 0.08),
            egui::Stroke::new(1.0, super::mix(&c.border, &c.accent, 0.55)),
        )
    } else if hovered {
        (c.raised, egui::Stroke::new(1.0, c.border))
    } else {
        (
            super::mix(&c.bg, &c.raised, 0.45),
            egui::Stroke::new(1.0, super::mix(&c.bg, &c.border, 0.65)),
        )
    };
    ui.painter().set(
        background,
        egui::epaint::RectShape::new(
            rect,
            design::CARD_RADIUS,
            fill,
            stroke,
            egui::StrokeKind::Inside,
        ),
    );
}

fn task_row_contents(
    ui: &mut Ui,
    ctx: &egui::Context,
    c: &C,
    snapshot: &SupervisorSnapshot,
    task: &TaskView,
    state: &mut SupervisorUiState,
    actions: &UiActionQueue,
) {
    ui.horizontal_wrapped(|ui| {
        design::status(ui, c, task_labels::task_state(&task.state));
        ui.label(RichText::new("/").size(12.0).color(c.muted));
        ui.label(
            RichText::new(task_labels::executor_label(task))
                .size(12.0)
                .color(c.muted),
        );
    });
    ui.add_space(3.0);
    let title = task_labels::task_title(&task.title);
    if ui
        .add(
            egui::Button::new(
                RichText::new(title)
                    .font(typography::display_font(
                        ui.ctx(),
                        typography::TASK_TITLE_SIZE,
                    ))
                    .color(c.txt),
            )
            .frame(false)
            .wrap(),
        )
        .on_hover_text("Open task details")
        .clicked()
    {
        state.select_task(snapshot, &task.task_id);
        actions.enqueue(SupervisorAction::LoadTask {
            task_id: task.task_id.clone(),
        });
    }
    wrapped_label(
        ui,
        RichText::new(&task.latest_update)
            .font(typography::display_font(ui.ctx(), typography::PROSE_SIZE))
            .line_height(Some(typography::PROSE_LINE_HEIGHT))
            .color(c.muted),
    );
    ui.add_space(5.0);
    ui.horizontal_wrapped(|ui| {
        if design::quiet_button(ui, c, "Details").clicked() {
            state.select_task(snapshot, &task.task_id);
            actions.enqueue(SupervisorAction::LoadTask {
                task_id: task.task_id.clone(),
            });
        }
        ui.separator();
        design::icon(ui, Icon::Arrow, c.muted, 16.0);
        let was_open = state.task_window_is_open(&task.task_id);
        if design::quiet_button(ui, c, "Open window").clicked()
            && state.open_task_window(snapshot, &task.task_id)
        {
            actions.enqueue(SupervisorAction::LoadTask {
                task_id: task.task_id.clone(),
            });
            if was_open {
                ctx.send_viewport_cmd_to(task_viewport_id(&task.task_id), ViewportCommand::Focus);
            }
        }
    });
}

pub(crate) fn task_viewport_id(task_id: &str) -> ViewportId {
    ViewportId::from_hash_of(("vibemux_task", task_id))
}
pub(crate) fn demo_badge(ui: &mut Ui, c: &C) {
    ui.label(RichText::new("DEMO").size(10.0).strong().color(c.warn));
}
pub fn wrapped_label(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).wrap())
}
pub(crate) fn content_column(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let width = ui.available_width().min(CONTENT_WIDTH);
    let inset = ((ui.available_width() - width) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(inset);
        ui.vertical(|ui| {
            ui.set_width(width);
            body(ui);
        });
    });
}
