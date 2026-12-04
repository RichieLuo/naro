use super::thumbnails::{PromptImage, RemoteImage, ThumbnailSource};
use super::{style::*, *};
use crate::{
    engine::{
        PermissionChoice, Question, QuestionAnswers, ReasoningChoice, Role,
        attachments::UserAttachment,
        usage::TokenCounts,
        work::{Agent, AgentStatus, FileChange, ReplyPart, Step, StepKind, StepStatus, Work},
    },
    service::{Approval, Delivery, Run},
};
use eframe::egui::{
    Align, Atom, AtomLayout, AtomLayoutResponse, Atoms, Button, Color32, FontId, Label, Layout,
    Margin, Rect, RichText, Stroke, StrokeKind, TextEdit, TextStyle, Ui, WidgetInfo, WidgetType,
    vec2,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

mod agents;
mod collaboration;
mod action_dialog;
mod composer;
mod conversation;
mod devices;
mod quota;
mod settings;
mod sidebar;
#[cfg(test)]
mod tests;

use action_dialog::*;
use composer::*;
use conversation::*;
use devices::*;
use quota::*;
#[cfg(test)]
use settings::*;
use sidebar::*;

pub(super) use devices::{DeviceTab, PairingQr, QuestionForm};
pub(super) use settings::{
    SettingsTab, settings_divider, settings_primary_button, settings_row,
};
pub(super) use agents::AgentInspection;
pub(super) use collaboration::HelperForms;

const COLUMN: f32 = 744.;
const TITLE_BAR_HEIGHT: f32 = 38.;
const WINDOW_BUTTONS_INSET: i8 = if cfg!(target_os = "macos") { 88 } else { 20 };
const QR_TARGET_SIZE: f32 = 200.;
const COMPOSER_MIN_EDITOR_ROWS: usize = 2;
const COMPOSER_MAX_EDITOR_HEIGHT: f32 = 172.;
const ACTION_DIALOG_INSET: i8 = 22;
const APPROVAL_DETAILS: &str = "approval details";


#[derive(Default)]
struct WindowHeader {
    #[cfg(target_os = "windows")]
    title_bar: Option<Rc<windows::TitleBar>>,
}

impl WindowHeader {
    fn caption_width(&self) -> f32 {
        #[cfg(target_os = "windows")]
        if self.title_bar.is_some() {
            return windows::CAPTION_BUTTONS_WIDTH;
        }
        0.
    }
}

fn window_header(
    ctx: &egui::Context,
    id: &'static str,
    left_inset: i8,
    header: &WindowHeader,
    layout: Layout,
    contents: impl FnOnce(&mut Ui),
) {
    let palette = Palette::from_context(ctx);
    egui::TopBottomPanel::top(id)
        .exact_height(TITLE_BAR_HEIGHT)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(palette.paper).inner_margin(Margin {
            left: left_inset,
            right: 14,
            ..Margin::ZERO
        }))
        .show(ctx, |ui| {
            let rect = ui.max_rect();
            ui.painter().hline(
                (rect.left() - f32::from(left_inset))..=(rect.right() + 14.),
                rect.bottom() - 0.5,
                Stroke::new(1., palette.line),
            );
            let content = rect.with_max_x((rect.right() - header.caption_width()).max(rect.left()));
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(content).layout(layout),
                contents,
            );
            #[cfg(target_os = "windows")]
            if let Some(title_bar) = &header.title_bar {
                title_bar.paint_buttons(ui, rect.with_max_x(rect.right() + 14.));
            }
        });
}

fn git_header_button(
    ui: &mut Ui,
    panel: &git::GitPanel,
    language: Language,
    compact: bool,
) -> egui::Response {
    let status = panel.status.as_ref().filter(|status| status.is_repo);
    let label = match status {
        Some(status) => match (&status.branch, &status.head_short) {
            (Some(branch), _) => branch.clone(),
            (None, Some(head)) => format!("HEAD · {head}"),
            _ => "Git".to_owned(),
        },
        None => "Git".to_owned(),
    };
    let mut tooltip = format!("{}\n{label}", language.text("Git 管理"));
    if let Some(status) = status
        && status.total_changes() > 0
    {
        tooltip.push_str(&format!(
            "\n{} ({})",
            language.text("变更"),
            status.total_changes()
        ));
    }
    let bounds = ui.available_rect_before_wrap();
    let max_width = (ui.ctx().content_rect().width() * 0.17).clamp(60., 156.);
    let bounds = Rect::from_x_y_ranges(
        (bounds.right() - max_width).max(bounds.left())..=bounds.right(),
        bounds.y_range(),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(bounds), |ui| {
        header_action(
            ui,
            Icon::GitBranch,
            (!compact).then_some(label.as_str()),
            &tooltip,
            panel.is_open(),
            panel.is_open(),
        )
    })
    .inner
}

fn header_action(
    ui: &mut Ui,
    icon: Icon,
    label: Option<&str>,
    tooltip: &str,
    selected: bool,
    accented: bool,
) -> egui::Response {
    let palette = Palette::of(ui);
    let color = if accented {
        palette.accent
    } else {
        palette.muted
    };
    let Some(label) = label else {
        return icon.button(ui, tooltip, color);
    };
    let button = icon
        .label(RichText::new(label).size(12.))
        .selected(selected)
        .atom_ui(ui);
    icon.paint_in(ui, &button, color);
    button.response.on_hover_text(tooltip)
}

fn header_tab(
    ui: &mut Ui,
    label: impl Into<egui::WidgetText>,
    name: &str,
    selected: bool,
) -> egui::Response {
    let response = ui
        .add(
            Button::new(label.into())
                .frame(false)
                .truncate()
                .min_size(vec2(0., TITLE_BAR_HEIGHT - 6.)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            response.enabled(),
            selected,
            name,
        )
    });
    let accent = Palette::of(ui).accent;
    if selected {
        ui.painter().hline(
            response.rect.x_range(),
            response.rect.bottom() - 0.5,
            Stroke::new(2., accent),
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(2.),
            4.,
            Stroke::new(1., accent),
            StrokeKind::Inside,
        );
    }
    response
}

#[cfg(test)]
#[test]
fn git_header_limits_long_branch_width() {
    let ctx = egui::Context::default();
    let header = WindowHeader::default();
    let mut panel = git::GitPanel::default();
    panel.status = Some(crate::git::GitStatus {
        is_repo: true,
        branch: Some(format!("feature/{}", "W".repeat(160))),
        ..Default::default()
    });
    for (width, bound) in [(680., 115.6), (1200., 156.)] {
        let mut rect = Rect::NOTHING;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 600.))),
                ..Default::default()
            },
            |ctx| {
                window_header(
                    ctx,
                    "git header test",
                    20,
                    &header,
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        rect = git_header_button(ui, &panel, Language::English, false).rect;
                    },
                );
            },
        );
        assert!(
            rect.width() <= bound + 0.5 && rect.width() > 60.,
            "{rect:?}"
        );
    }
}

fn window_drag_area(ui: &Ui, rect: Rect) {
    if cfg!(target_os = "macos") && rect.is_positive() {
        let area = ui.interact(rect, ui.id().with("window drag area"), egui::Sense::drag());
        if area.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }
}


fn centered(ui: &mut Ui, width: f32, render: impl FnOnce(&mut Ui)) {
    let width = width.min(ui.available_width()).max(1.);
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.allocate_ui_with_layout(vec2(width, 0.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            render(ui);
        });
    });
}

fn centered_loading(ui: &mut Ui, message: &str) {
    let bounds = ui.available_rect_before_wrap();
    let size = bounds.size().min_elem().min(20.);
    if size <= 4. {
        return;
    }
    let color = Palette::of(ui).accent;
    let label = Language::in_ui(ui).text(message);
    ui.put(bounds, egui::Spinner::new().size(size).color(color))
        .widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, label));
}


impl Desktop {
    pub(super) fn paint(&mut self, ctx: &egui::Context) {
        let palette = Palette::from_context(ctx);
        #[cfg(target_os = "windows")]
        if let Some(title_bar) = &self.windows_title_bar {
            title_bar.sidebar_drag.set(Rect::NOTHING);
        }
        let header = WindowHeader {
            #[cfg(target_os = "windows")]
            title_bar: self.windows_title_bar.clone(),
        };
        if self.settings_page.is_some() {
            self.chat_menu.hide(ctx);
            self.settings(ctx, &header);
            self.paint_cli_import_dialog(ctx);
            return;
        }
        // Keep both the chat and right panel readable on smaller windows. The session
        // list returns when the panel closes or the window is widened.
        self.sync_git_cwd(ctx);
        if self.files.is_open() {
            self.git.close();
            self.tree.close();
        }
        let show_sidebar = !(self.files.is_open() || self.git.is_open() || self.tree.is_open())
            || ctx.content_rect().width() >= 1080.;
        if show_sidebar {
            self.sidebar(ctx, &header);
        }
        let has_routing_tab = self.has_routing_monitor();
        if !has_routing_tab {
            self.view.routing_tab_selected = false;
        }
        self.conversation_header(ctx, show_sidebar, &header, has_routing_tab);
        if self.files.show(ctx) {
            self.files.close();
            self.tree.open();
        }
        let status = self.git.status.as_ref().filter(|status| status.is_repo);
        if let Some(command) = self
            .tree
            .show(ctx, status, self.git.serial, self.git.loading)
        {
            self.handle_tree_command(ctx, command);
        }
        if let Some(command) = self.git.show(ctx) {
            self.handle_git_command(ctx, command);
        }

        if !self.view.routing_tab_selected {
            let chat_bounds = ctx.available_rect();
            let editor_max_height = (chat_bounds.height() * 0.3).min(COMPOSER_MAX_EDITOR_HEIGHT);
            let composer = egui::TopBottomPanel::bottom("composer")
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(palette.conversation)
                        .inner_margin(Margin::symmetric(20, 16)),
                )
                .show(ctx, |ui| {
                    centered(ui, COLUMN, |ui| self.composer(ui, ctx, editor_max_height));
                });
            if (composer.response.rect.bottom() - chat_bounds.bottom()).abs() > 0.5 {
                ctx.request_repaint();
            }
        }
        if let Some(error) = self
            .active_attention()
            .and_then(|entry| entry.unread_error.clone())
        {
            self.view.attention_error = Some(error);
        }
        if self.view.run.is_none()
            && self.view.snapshot.is_none()
            && let Some(entry) = self.active_attention()
            && entry.conversation_id.is_empty()
            && let Some(reply) = &entry.unread_reply
            && self.view.attention_run.as_ref() == Some(reply)
            && self.view.last_finished.as_ref() == Some(reply)
        {
            self.view.unavailable_attention_reply = Some(reply.clone());
        }
        let conversation_visible = egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.conversation)
                    .inner_margin(Margin::symmetric(20, 0)),
            )
            .show(ctx, |ui| {
                if self.view.routing_tab_selected {
                    self.chat_menu.hide(ctx);
                    egui::ScrollArea::vertical()
                        .id_salt(("routing", self.epoch))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_space(24.);
                            centered(ui, COLUMN, |ui| self.render_routing_monitor(ui));
                        });
                    return false;
                }
                if self.view.history_loading
                    && !self.view.history_loaded
                    && self.view.run.is_none()
                    && self.view.snapshot.is_none()
                    && self.view.outgoing.is_empty()
                {
                    self.chat_menu.hide(ctx);
                    centered_loading(ui, "正在读取原会话…");
                    return false;
                }
                let empty = self.view.is_new();
                self.chat_menu.begin(ui);
                let chat = egui::ScrollArea::vertical()
                    .id_salt(("chat", self.epoch))
                    .stick_to_bottom(!empty || !self.view.outgoing.is_empty())
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if empty {
                            ui.add_space((ui.available_height() * 0.19).clamp(24., 104.));
                            centered(ui, 450., |ui| self.new_session_form(ui, ctx));
                            if !self.view.outgoing.is_empty() {
                                ui.add_space(20.);
                                centered(ui, COLUMN, |ui| {
                                    self.render_outgoing(ui, &ConversationModels::default());
                                });
                            }
                        } else {
                            ui.add_space(24.);
                            centered(ui, COLUMN, |ui| self.conversation(ui));
                        }
                        ui.add_space(20.);
                        if std::mem::take(&mut self.view.reveal_outgoing) {
                            ui.scroll_to_cursor(Some(Align::Max));
                        }
                    });
                if let Some(path) = self.chat_menu.show(ui) {
                    let cwd = self
                        .view
                        .session
                        .as_ref()
                        .map_or_else(|| self.folder.clone(), |session| session.cwd.clone());
                    self.files.open(ctx, path, &cwd);
                }
                !empty
                    && chat.content_size.y - chat.state.offset.y - chat.inner_rect.height() <= 24.
            })
            .inner;
        let snapshot = self.view.snapshot.as_ref();
        show_approval_details(
            ctx,
            snapshot.and_then(|snapshot| snapshot.approval.as_ref()),
            snapshot.and_then(|snapshot| snapshot.active_permission_mode.as_ref()),
        );
        self.paint_agent_inspection(ctx);
        self.devices(ctx);
        self.privacy_modal(ctx);
        self.pending_pairing_modal(ctx);
        if self.quota_dialog {
            self.paint_quota_dialog(ctx);
        } else {
            self.questions(ctx);
        }
        self.paint_action_dialog(ctx);
        self.paint_cli_import_dialog(ctx);
        if let Some(command) = self.git.show_diff_modal(ctx) {
            self.handle_git_command(ctx, command);
        }
        let preview_top_inset = if header.caption_width() > 0. {
            TITLE_BAR_HEIGHT
        } else {
            0.
        };
        self.thumbnails.show_preview(ctx, preview_top_inset);
        #[cfg(not(target_os = "macos"))]
        if let Some((editor_id, dialog)) = &mut self.attachment_picker {
            let editor_id = *editor_id;
            dialog.update(ctx);
            if let Some(paths) = dialog.take_picked_multiple() {
                self.attachment_picker = None;
                self.accept_attachments(ctx, editor_id, paths);
            } else if matches!(dialog.state(), egui_file_dialog::DialogState::Cancelled) {
                self.attachment_picker = None;
            }
        }
        if conversation_visible {
            self.acknowledge_visible_attention(ctx);
        }
    }

    fn header_drag_area(&self, ui: &Ui) {
        let rect = ui.available_rect_before_wrap();
        window_drag_area(ui, rect);
        #[cfg(target_os = "windows")]
        if let Some(title_bar) = &self.windows_title_bar {
            title_bar
                .header_drag
                .set(rect * ui.ctx().pixels_per_point());
        }
    }

    fn conversation_header(
        &mut self,
        ctx: &egui::Context,
        show_sidebar: bool,
        header: &WindowHeader,
        has_routing_tab: bool,
    ) {
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let inset = if show_sidebar {
            20
        } else {
            WINDOW_BUTTONS_INSET
        };
        window_header(
            ctx,
            "header",
            inset,
            header,
            Layout::right_to_left(Align::Center),
            |ui| {
                let device_label = match &self.remote {
                    Some(remote) => {
                        language.format("当前设备 · {name}", &[("name", remote.name())])
                    }
                    None => language.text("设备连接").to_owned(),
                };
                let device_text = engine::cut(&device_label, 32);
                let compact = has_routing_tab
                    && ui.available_width()
                        < 540.
                            + ui.painter()
                                .layout_no_wrap(
                                    device_text.to_owned(),
                                    FontId::proportional(12.),
                                    palette.ink,
                                )
                                .size()
                                .x;
                if header_action(
                    ui,
                    Icon::Devices,
                    (!compact).then_some(device_text),
                    &device_label,
                    false,
                    self.remote.is_some(),
                )
                .clicked()
                {
                    if self.remote.is_some()
                        || self.target_device_pending
                        || self.pending_remote_pairing.is_some()
                    {
                        self.device_tab = DeviceTab::Connect;
                    }
                    self.pair_dialog = true;
                }
                if self.current_git_cwd().is_some() {
                    if git_header_button(ui, &self.git, language, compact).clicked() {
                        self.toggle_git_panel(ctx);
                    }
                    // File previews read from this machine, so remote workspaces have no tree.
                    if self.remote.is_none() {
                        let open = self.tree.is_open();
                        if header_action(
                            ui,
                            Icon::Folder,
                            (!compact).then_some(language.text("文件")),
                            language.text("文件目录"),
                            open,
                            open,
                        )
                        .clicked()
                        {
                            self.toggle_tree_panel(ctx);
                        }
                    }
                }
                if self.view.session.is_some() {
                    let trigger = Icon::More.button(ui, language.text("会话操作"), palette.muted);
                    egui::Popup::menu(&trigger)
                        .frame(popup(palette, Margin::same(8)))
                        .show(|ui| {
                            ui.set_width(204.);
                            self.session_action_menu(ui, ctx);
                        });
                }
                if self.view.title.is_some() && !compact {
                    ui.label(
                        RichText::new(self.view.provider.label())
                            .color(palette.muted)
                            .size(11.5),
                    );
                    let (dot, _) = ui.allocate_exact_size(vec2(4., 4.), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 2., palette.accent);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    self.conversation_title(ui, has_routing_tab);
                    self.header_drag_area(ui);
                });
            },
        );
    }


    fn conversation_title(&mut self, ui: &mut Ui, has_routing_tab: bool) {
        let palette = Palette::of(ui);
        let title = self
            .view
            .title
            .as_deref()
            .unwrap_or(self.language.text("工作台"));
        let project = self.view.session.as_ref().map(|session| {
            let name = self
                .project_by_id(&session.project_id)
                .map(|project| project.name.as_str())
                .or_else(|| session.cwd.file_name().and_then(|name| name.to_str()));
            (name, session.cwd.to_string_lossy())
        });
        if has_routing_tab {
            let routing_selected = self.view.routing_tab_selected;
            let routing_label = self.language.text("路由组");
            let routing_text = RichText::new(routing_label)
                .size(12.5)
                .color(if routing_selected {
                    palette.ink
                } else {
                    palette.muted
                });
            let routing_width = ui
                .painter()
                .layout_no_wrap(
                    routing_label.to_owned(),
                    FontId::proportional(12.5),
                    palette.ink,
                )
                .size()
                .x;
            let title_width = (ui.available_width() - routing_width - 24.).clamp(1., 420.);
            let mut label = egui::text::LayoutJob::default();
            label.append(
                title,
                0.,
                egui::TextFormat {
                    font_id: FontId::proportional(13.),
                    color: if routing_selected {
                        palette.muted
                    } else {
                        palette.ink
                    },
                    ..Default::default()
                },
            );
            if let Some((name, path)) = &project {
                label.append(
                    name.unwrap_or(path),
                    7.,
                    egui::TextFormat {
                        font_id: FontId::proportional(11.5),
                        color: palette.muted,
                        ..Default::default()
                    },
                );
            }
            let chat_tab = ui
                .scope(|ui| {
                    ui.set_max_width(title_width);
                    header_tab(ui, label, title, !routing_selected).on_hover_text(title)
                })
                .inner;
            ui.add_space(8.);
            let routing_tab = header_tab(ui, routing_text, routing_label, routing_selected);
            if chat_tab.clicked() || routing_tab.clicked() {
                self.view.routing_tab_selected = routing_tab.clicked();
            }
            return;
        }
        let text_width = (ui.available_width() - 24.).max(0.);
        let project_width = if project.is_some() {
            (text_width * 0.34).min(220.)
        } else {
            0.
        };
        ui.scope(|ui| {
            ui.set_max_width(text_width - project_width);
            ui.add(Label::new(RichText::new(title).size(13.)).truncate())
                .on_hover_text(title);
        });
        if let Some((name, path)) = project {
            ui.scope(|ui| {
                ui.set_max_width(project_width);
                ui.add(
                    Label::new(
                        RichText::new(name.unwrap_or(&path))
                            .color(palette.muted)
                            .size(11.5),
                    )
                    .truncate(),
                )
                .on_hover_text(path.as_ref());
            });
        }
    }

}
