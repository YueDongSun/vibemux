#![forbid(unsafe_code)]
//! Claude Desktop style sidebar: brand row, New task, navigation, Recents,
//! and a workspace menu. Collapses to a 56 px icon rail (ADR 030 §4).
use super::{
    C,
    design::{self, Icon},
    supervisor_state::MainPage,
    task_labels, typography,
};
use crate::{project_folder, supervisor_model::SupervisorSnapshot, theme::serialize::same_folder};
use egui::{self, RichText, Sense, Ui, vec2};
use std::path::{Path, PathBuf};

pub const SIDEBAR_WIDTH: f32 = 260.0;
pub const SIDEBAR_RAIL_WIDTH: f32 = 56.0;
pub const SIDEBAR_PANEL_ID: &str = "supervisor_sidebar";
pub const NEW_TASK_BUTTON_ID: &str = "sidebar_new_task";
pub const TOGGLE_BUTTON_ID: &str = "sidebar_toggle";
pub const WORKSPACE_BUTTON_ID: &str = "sidebar_workspace";
const ROW_HEIGHT: f32 = 34.0;
const RECENT_ROW_HEIGHT: f32 = 30.0;
/// Folders listed in the sidebar; the dialog lists every recent folder.
const MAX_SIDEBAR_FOLDERS: usize = 4;

pub struct SidebarView<'a> {
    pub snapshot: &'a SupervisorSnapshot,
    pub page: MainPage,
    pub welcome_active: bool,
    pub collapsed: bool,
    pub selected_task_id: Option<&'a str>,
    /// The full-page settings are open, so no page is highlighted.
    pub settings_open: bool,
    /// The folder the GUI observes, if any.
    pub active_folder: Option<&'a Path>,
    /// Recently opened folders, most recent first.
    pub recent_folders: &'a [PathBuf],
}

#[derive(Default)]
pub struct SidebarActions {
    pub page: Option<MainPage>,
    pub open_settings: bool,
    pub open_diagnostics: bool,
    pub task_id: Option<String>,
    pub new_task: bool,
    pub toggle_collapsed: bool,
    pub open_folder_dialog: bool,
    pub switch_folder: Option<PathBuf>,
}

#[must_use]
pub const fn width_for(collapsed: bool) -> f32 {
    if collapsed {
        SIDEBAR_RAIL_WIDTH
    } else {
        SIDEBAR_WIDTH
    }
}

pub fn render(ui: &mut Ui, c: &C, view: &SidebarView<'_>) -> SidebarActions {
    let mut actions = SidebarActions::default();
    if view.collapsed {
        render_rail(ui, c, view, &mut actions);
    } else {
        render_expanded(ui, c, view, &mut actions);
    }
    actions
}

fn render_expanded(ui: &mut Ui, c: &C, view: &SidebarView<'_>, actions: &mut SidebarActions) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 14))
        .show(ui, |ui| {
            ui.set_min_width(SIDEBAR_WIDTH - 24.0);
            egui::Panel::bottom("sidebar_workspace_panel")
                .frame(egui::Frame::NONE)
                .show_separator_line(false)
                .show_inside(ui, |ui| {
                    ui.add_space(8.0);
                    workspace_button(ui, c, view.snapshot, actions);
                });
            ui.horizontal(|ui| {
                design::brand_mark(ui, c, 24.0);
                ui.add_space(6.0);
                ui.label(
                    RichText::new("VibeMux")
                        .font(typography::display_font(ui.ctx(), 19.0))
                        .color(c.txt),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle = design::icon_button(
                        ui,
                        c,
                        Icon::SidebarToggle,
                        "Collapse sidebar",
                        egui::Id::new(TOGGLE_BUTTON_ID),
                    );
                    if toggle.clicked() {
                        actions.toggle_collapsed = true;
                    }
                });
            });
            ui.add_space(14.0);
            if new_task_row(ui, c) {
                actions.new_task = true;
            }
            ui.add_space(4.0);
            let conversation = !view.settings_open
                && view.page == MainPage::CoordinatorChat
                && !view.welcome_active;
            if design::nav_row(ui, c, "Conversation", Icon::Chat, conversation) {
                actions.page = Some(MainPage::CoordinatorChat);
            }
            let console = !view.settings_open && view.page == MainPage::Console;
            if design::nav_row(ui, c, "Console", Icon::Grid, console) {
                actions.page = Some(MainPage::Console);
            }
            let collaborate = !view.settings_open && view.page == MainPage::Collaborate;
            if design::nav_row(ui, c, "Collaborate", Icon::Share, collaborate) {
                actions.page = Some(MainPage::Collaborate);
            }
            ui.add_space(18.0);
            folders_section(ui, c, view, actions);
            ui.add_space(18.0);
            ui.label(RichText::new("Recents").size(12.0).color(c.muted));
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("sidebar_recents")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if view.snapshot.tasks.is_empty() {
                        ui.label(
                            RichText::new("Tasks appear here when assigned.")
                                .size(12.0)
                                .color(c.muted),
                        );
                    }
                    for task in &view.snapshot.tasks {
                        let selected = view.selected_task_id == Some(task.task_id.as_str());
                        if recent_row(ui, c, &task.title, &task.state, selected).clicked() {
                            actions.task_id = Some(task.task_id.clone());
                        }
                    }
                });
        });
}

fn render_rail(ui: &mut Ui, c: &C, view: &SidebarView<'_>, actions: &mut SidebarActions) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(0, 14))
        .show(ui, |ui| {
            ui.set_min_width(SIDEBAR_RAIL_WIDTH);
            ui.vertical_centered(|ui| {
                design::brand_mark(ui, c, 26.0);
                ui.add_space(10.0);
                let chat_active = !view.settings_open
                    && view.page == MainPage::CoordinatorChat
                    && !view.welcome_active;
                let console_active = !view.settings_open && view.page == MainPage::Console;
                let collaborate_active = !view.settings_open && view.page == MainPage::Collaborate;
                let buttons = [
                    (
                        Icon::SidebarToggle,
                        "Expand sidebar",
                        TOGGLE_BUTTON_ID,
                        false,
                    ),
                    (Icon::Plus, "New task", NEW_TASK_BUTTON_ID, false),
                    (
                        Icon::Chat,
                        "Conversation",
                        "sidebar_rail_conversation",
                        chat_active,
                    ),
                    (
                        Icon::Grid,
                        "Console",
                        "sidebar_rail_console",
                        console_active,
                    ),
                    (
                        Icon::Share,
                        "Collaborate",
                        "sidebar_rail_collaborate",
                        collaborate_active,
                    ),
                    (Icon::Folder, "Open folder…", "sidebar_rail_folder", false),
                    (
                        Icon::Settings,
                        "Settings",
                        "sidebar_rail_settings",
                        view.settings_open,
                    ),
                ];
                for (kind, tooltip, id, active) in buttons {
                    if design::icon_button_active(ui, c, kind, tooltip, egui::Id::new(id), active)
                        .clicked()
                    {
                        match kind {
                            Icon::SidebarToggle => actions.toggle_collapsed = true,
                            Icon::Plus => actions.new_task = true,
                            Icon::Chat => actions.page = Some(MainPage::CoordinatorChat),
                            Icon::Grid => actions.page = Some(MainPage::Console),
                            Icon::Share => actions.page = Some(MainPage::Collaborate),
                            Icon::Folder => actions.open_folder_dialog = true,
                            _ => actions.open_settings = true,
                        }
                    }
                    ui.add_space(6.0);
                }
            });
        });
}

/// The folders to list: the active folder first when it is not a recent
/// one (such as the start-up directory), then the recent folders.
fn listed_folders(view: &SidebarView<'_>) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(active) = view.active_folder
        && !view
            .recent_folders
            .iter()
            .any(|recent| same_folder(recent, active))
    {
        folders.push(active.to_path_buf());
    }
    folders.extend(view.recent_folders.iter().cloned());
    folders.truncate(MAX_SIDEBAR_FOLDERS);
    folders
}

fn folders_section(ui: &mut Ui, c: &C, view: &SidebarView<'_>, actions: &mut SidebarActions) {
    ui.label(RichText::new("Folders").size(12.0).color(c.muted));
    ui.add_space(4.0);
    for folder in listed_folders(view) {
        let active = view
            .active_folder
            .is_some_and(|active| same_folder(active, &folder));
        if folder_row(ui, c, &folder, active).clicked() && !active {
            actions.switch_folder = Some(folder);
        }
    }
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), RECENT_ROW_HEIGHT),
        Sense::click(),
    );
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, design::BUTTON_RADIUS, c.raised);
    }
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "+  Open folder…",
        egui::FontId::proportional(13.0),
        c.muted,
    );
    design::paint_focus_ring(ui, &response, design::BUTTON_RADIUS, c);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Open folder"));
    if response.clicked() {
        actions.open_folder_dialog = true;
    }
}

fn folder_row(ui: &mut Ui, c: &C, folder: &Path, active: bool) -> egui::Response {
    let name = project_folder::display_name(folder);
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), RECENT_ROW_HEIGHT),
        Sense::click(),
    );
    if active || response.hovered() {
        ui.painter().rect_filled(
            rect,
            design::BUTTON_RADIUS,
            if active { c.accent_bg } else { c.raised },
        );
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(8.0, 6.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    design::icon(
        &mut child,
        Icon::Folder,
        if active { c.accent } else { c.muted },
        16.0,
    );
    child.add_space(6.0);
    child.add(
        egui::Label::new(RichText::new(&name).size(13.0).color(if active {
            c.txt
        } else {
            c.muted
        }))
        .truncate(),
    );
    design::paint_focus_ring(ui, &response, design::BUTTON_RADIUS, c);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, &name)
    });
    response.on_hover_text(folder.display().to_string())
}

fn new_task_row(ui: &mut Ui, c: &C) -> bool {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW_HEIGHT));
    let response = ui.interact(rect, egui::Id::new(NEW_TASK_BUTTON_ID), Sense::click());
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, design::BUTTON_RADIUS, c.raised);
    }
    let circle = egui::pos2(rect.left() + 18.0, rect.center().y);
    ui.painter().circle_filled(circle, 10.0, c.accent);
    let plus_color = if c.light { egui::Color32::WHITE } else { c.bg };
    let plus = egui::Stroke::new(1.6, plus_color);
    ui.painter()
        .line_segment([circle - vec2(4.5, 0.0), circle + vec2(4.5, 0.0)], plus);
    ui.painter()
        .line_segment([circle - vec2(0.0, 4.5), circle + vec2(0.0, 4.5)], plus);
    ui.painter().text(
        egui::pos2(rect.left() + 38.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "New task",
        egui::FontId::proportional(14.0),
        c.txt,
    );
    design::paint_focus_ring(ui, &response, design::BUTTON_RADIUS, c);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "New task"));
    response.clicked()
}

fn recent_row(ui: &mut Ui, c: &C, title: &str, state: &str, selected: bool) -> egui::Response {
    let title = task_labels::task_title(title);
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), RECENT_ROW_HEIGHT),
        Sense::click(),
    );
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            design::BUTTON_RADIUS,
            if selected { c.accent_bg } else { c.raised },
        );
    }
    if matches!(
        state,
        "in_progress" | "running" | "blocked" | "input_required" | "done" | "succeeded" | "failed"
    ) {
        ui.painter().circle_filled(
            egui::pos2(rect.left() + 9.0, rect.center().y),
            3.0,
            design::state_color(c, state),
        );
    }
    let text_left = rect.left() + 20.0;
    let galley = egui::WidgetText::from(RichText::new(title).size(13.0).color(if selected {
        c.txt
    } else {
        c.muted
    }))
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.right() - 6.0 - text_left).max(0.0),
        egui::TextStyle::Button,
    );
    ui.painter().galley(
        egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
        galley,
        c.muted,
    );
    design::paint_focus_ring(ui, &response, design::BUTTON_RADIUS, c);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    response.on_hover_text(title)
}

fn workspace_button(
    ui: &mut Ui,
    c: &C,
    snapshot: &SupervisorSnapshot,
    actions: &mut SidebarActions,
) {
    let name = if snapshot.project_name.trim().is_empty() {
        "Local workspace"
    } else {
        snapshot.project_name.as_str()
    };
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 42.0));
    let response = ui.interact(rect, egui::Id::new(WORKSPACE_BUTTON_ID), Sense::click());
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, design::BUTTON_RADIUS, c.raised);
    }
    let initial: String = name
        .chars()
        .next()
        .map_or_else(|| "V".to_string(), |first| first.to_uppercase().collect());
    let badge = egui::pos2(rect.left() + 18.0, rect.center().y);
    ui.painter().circle_filled(badge, 13.0, c.accent_bg);
    ui.painter().text(
        badge,
        egui::Align2::CENTER_CENTER,
        initial,
        egui::FontId::proportional(13.0),
        c.accent_text,
    );
    let conn_dot = match snapshot.connection.status {
        crate::supervisor_model::ConnectionStatus::Connected => c.ok,
        crate::supervisor_model::ConnectionStatus::Connecting => c.warn,
        _ => c.muted,
    };
    let dot_pos = badge + vec2(9.5, 9.5);
    ui.painter().circle_filled(dot_pos, 4.2, c.surf);
    ui.painter().circle_filled(dot_pos, 2.8, conn_dot);
    let text_left = rect.left() + 40.0;
    ui.painter().text(
        egui::pos2(text_left, rect.center().y - 7.0),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(13.0),
        c.txt,
    );
    ui.painter().text(
        egui::pos2(text_left, rect.center().y + 9.0),
        egui::Align2::LEFT_CENTER,
        "Local workspace",
        egui::FontId::proportional(11.0),
        c.muted,
    );
    design::paint_focus_ring(ui, &response, design::BUTTON_RADIUS, c);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Workspace menu")
    });
    egui::Popup::menu(&response).show(|ui| {
        ui.set_min_width(200.0);
        if ui.button("Open folder…").clicked() {
            actions.open_folder_dialog = true;
        }
        if ui.button("Settings").clicked() {
            actions.open_settings = true;
        }
        if ui.button("Diagnostics").clicked() {
            actions.open_diagnostics = true;
        }
    });
}
