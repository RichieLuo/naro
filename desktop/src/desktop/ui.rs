use super::thumbnails::{PromptImage, RemoteImage, ThumbnailSource, Thumbnails};
use super::team_workspace::{TeamLayoutMode, TeamTabId};
use super::{style::*, *};
use crate::{
    engine::{
        PermissionChoice, Question, QuestionAnswers, Role,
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
mod conversation_tabs;
mod devices;
mod effort_wave;
mod home_playground;
mod model_picker;
mod quota;
mod run_indicator;
mod scheduler;
mod scheduler_integration;
mod settings;
mod sidebar;
mod teams;
mod team_workspace;
mod live_org_chart;
mod thinking_fidget;
#[cfg(test)]
mod tests;

use action_dialog::*;
use composer::*;
use conversation::*;
use devices::*;
#[cfg(test)]
use effort_wave::*;
use quota::*;
#[cfg(test)]
use settings::*;
use sidebar::*;

pub(super) use devices::{DeviceTab, PairingQr, QuestionForm};
pub(super) use scheduler::SchedulerState as ScheduledTasks;
pub(super) use teams::{PlanApprovalState, TeamsState};
pub(super) use settings::{
    SettingsTab, settings_divider, settings_primary_button, settings_row,
};
pub(super) use agents::AgentInspection;
pub(super) use collaboration::HelperForms;
pub(super) use effort_wave::EffortWaveState;
pub(super) use home_playground::HomePlayground;
pub(super) use thinking_fidget::ThinkingFidgetState;

const COLUMN: f32 = 744.;
const TITLE_BAR_HEIGHT: f32 = 38.;
const WINDOW_BUTTONS_INSET: i8 = if cfg!(target_os = "macos") { 88 } else { 20 };
const QR_TARGET_SIZE: f32 = 200.;
const COMPOSER_MIN_EDITOR_ROWS: usize = 2;
const COMPOSER_MAX_EDITOR_HEIGHT: f32 = 172.;
const ACTION_DIALOG_INSET: i8 = 22;
const APPROVAL_DETAILS: &str = "approval details";

fn provider_logo_texture(ctx: &egui::Context, provider: Provider) -> egui::TextureHandle {
    let key = egui::Id::new(("provider logo", provider));
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key)) {
        return texture;
    }
    let bytes: &[u8] = match provider {
        Provider::Codex => include_bytes!("../../../web/public/providers/openai.png"),
        Provider::Claude => include_bytes!("../../../web/public/providers/claude.png"),
        Provider::Antigravity => include_bytes!("../../../web/public/providers/antigravity.png"),
        Provider::Grok => include_bytes!("../../../web/public/providers/grok.png"),
        Provider::DeepSeek => include_bytes!("../../../web/public/providers/deepseek.png"),
        Provider::Muse => include_bytes!("../../../web/public/providers/muse.png"),
    };
    let mut image = image::load_from_memory(bytes)
        .expect("bundled provider logo")
        .into_rgba8();
    if matches!(provider, Provider::Codex | Provider::Grok) {
        // White RGB preserves the template's alpha when tinted for either theme.
        for pixel in image.pixels_mut() {
            pixel.0[..3].fill(255);
        }
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    let texture = ctx.load_texture(
        format!("provider logo {provider:?}"),
        image,
        // A 96px mark is displayed at 14pt. Bilinear filtering alone skips
        // fine strokes at that reduction; trilinear mipmaps prefilter them.
        egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
    );
    ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
    texture
}

fn provider_logo_tint(ui: &Ui, provider: Provider) -> Color32 {
    match provider {
        Provider::Codex | Provider::Grok => Palette::of(ui).ink,
        _ => Color32::WHITE,
    }
}

fn provider_logo(ui: &Ui, provider: Provider) -> egui::Image<'static> {
    let texture = provider_logo_texture(ui.ctx(), provider);
    egui::Image::new((texture.id(), vec2(14., 14.))).tint(provider_logo_tint(ui, provider))
}

fn paint_provider_logo(ui: &Ui, provider: Provider, rect: Rect) {
    ui.painter().image(
        provider_logo_texture(ui.ctx(), provider).id(),
        rect,
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        provider_logo_tint(ui, provider),
    );
}

fn provider_combo<R>(
    ui: &mut Ui,
    provider: Option<Provider>,
    combo: egui::ComboBox,
    options: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let Some(provider) = provider else {
        return combo.show_ui(ui, options);
    };
    ui.horizontal(|ui| {
        let rtl = ui.layout().prefer_right_to_left();
        let logo = provider_logo(ui, provider);
        if !rtl {
            ui.add(logo.clone());
        }
        let response = combo.show_ui(ui, options);
        if rtl {
            ui.add(logo);
        }
        response
    })
    .inner
}

fn format_local_time(date: chrono::DateTime<chrono::Utc>) -> String {
    date.with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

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

fn show_chat_scroll(
    ui: &mut Ui,
    epoch: u64,
    reset: bool,
    follow_latest: bool,
    contents: impl FnOnce(&mut Ui),
) -> egui::scroll_area::ScrollAreaOutput<()> {
    let salt = ("chat", epoch);
    if reset {
        // egui can restore a scroll position saved by an earlier launch with the same epoch.
        let id = ui.make_persistent_id(egui::Id::new(salt));
        ui.ctx()
            .data_mut(|data| data.remove::<egui::scroll_area::State>(id));
    }
    let pane = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    let chat = egui::ScrollArea::vertical()
        .id_salt(salt)
        .scroll_source(SCROLL_SOURCE)
        .stick_to_bottom(follow_latest)
        .auto_shrink([false, false])
        .show(ui, contents);
    let bottom = chat.content_size.y - chat.inner_rect.height();
    if follow_latest && bottom - chat.state.offset.y > 1. {
        let viewport = pane.intersect(chat.inner_rect);
        const SIZE: f32 = 34.;
        const INSET: f32 = 10.;
        if viewport.width() >= SIZE && viewport.height() >= SIZE + INSET {
            let center = egui::pos2(viewport.center().x, viewport.bottom() - INSET - SIZE / 2.);
            let rect = Rect::from_center_size(center, vec2(SIZE, SIZE));
            let label = Language::in_ui(ui).text("回到底部");
            let response = ui
                .interact(rect, chat.id.with("scroll to bottom"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(label);
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
            let palette = Palette::of(ui);
            let (fill, border) = if response.hovered() || response.has_focus() {
                (palette.tint, palette.tint_line)
            } else {
                (palette.paper, palette.line)
            };
            ui.painter()
                .circle(center, SIZE / 2., fill, Stroke::new(1., border));
            Icon::Down.paint(ui.painter(), center, palette.ink);
            if response.clicked() {
                // Start at the measured bottom and restore egui's sticky mode for incoming text.
                let mut state = egui::scroll_area::State::default();
                state.offset.y = bottom;
                state.store(ui.ctx(), chat.id);
                ui.ctx().request_repaint();
            }
        }
    }
    chat
}


impl Desktop {
    pub(super) fn paint(&mut self, ctx: &egui::Context) {
        let palette = Palette::from_context(ctx);
        let chat_page = self.settings_page.is_none()
            && !self.scheduled_tasks.open
            && !self.teams_page.open;
        let animate_home = chat_page && effort_wave::motion_allowed(ctx);
        self.home_playground.set_motion(animate_home);
        self.home_playground.observe_input(ctx);
        if !chat_page {
            self.home_playground.set_home(None);
        }
        #[cfg(target_os = "windows")]
        if let Some(title_bar) = &self.windows_title_bar {
            title_bar.sidebar_drag.set(Rect::NOTHING);
        }
        let header = WindowHeader {
            #[cfg(target_os = "windows")]
            title_bar: self.windows_title_bar.clone(),
        };
        if ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)
        }) {
            if self.settings_page.is_some() {
                let has_child_modal = self.privacy_dialog
                    || self.cli_import.is_some()
                    || self
                        .settings_page
                        .as_ref()
                        .is_some_and(|page| page.routing_import.is_some());
                if !has_child_modal {
                    self.settings_page = None;
                }
            } else {
                self.open_settings();
                ctx.memory_mut(|memory| memory.stop_text_input());
            }
        }
        if self.settings_page.is_some() {
            self.chat_menu.hide(ctx);
            self.files.hide_menu(ctx);
        }
        if self.scheduled_tasks.open {
            self.chat_menu.hide(ctx);
            self.files.hide_menu(ctx);
            self.paint_scheduler_page(ctx, &header);
            self.settings(ctx);
            self.privacy_modal(ctx);
            self.paint_cli_import_dialog(ctx);
            self.paint_in_app_notifications(ctx);
            return;
        }
        if self.teams_page.open {
            self.chat_menu.hide(ctx);
            self.files.hide_menu(ctx);
            self.paint_teams_page(ctx, &header);
            self.settings(ctx);
            self.privacy_modal(ctx);
            self.paint_cli_import_dialog(ctx);
            self.paint_in_app_notifications(ctx);
            return;
        }
        // Keep both the chat and right panel readable on smaller windows. The session
        // list returns when the panel closes or the window is widened.
        let show_sidebar = !(self.files.is_open() || self.git.is_open() || self.tree.is_open())
            || ctx.content_rect().width() >= 1080.;
        if show_sidebar {
            self.sidebar(ctx, &header);
        }
        // Clicking the sidebar may have changed the active workspace folder and preview.
        self.sync_git_cwd(ctx);
        if self.files.is_open() {
            self.git.close();
            self.tree.close();
        }
        let has_routing_tab = self.has_routing_monitor();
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

        let chat_bounds = ctx.available_rect();
        let editor_max_height = (chat_bounds.height() * 0.3).min(COMPOSER_MAX_EDITOR_HEIGHT);
        let approval_max_height = (chat_bounds.height() * 0.45).clamp(140., 380.);
        self.sync_home_playground(ctx, has_routing_tab);
        let effort_palette = self.selected_effort_palette();
        let wave = self.composer_effort_wave(ctx, chat_bounds, effort_palette, animate_home);
        let has_wave = wave.is_some();
        let composer = egui::TopBottomPanel::bottom("composer")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.conversation)
                    .inner_margin(Margin::symmetric(20, 16)),
            )
            .show(ctx, |ui| {
                let background = wave.as_ref().map(|_| {
                    let painter = ui.painter().clone();
                    let slot = painter.add(egui::Shape::Noop);
                    (painter, slot)
                });
                centered(ui, COLUMN, |ui| {
                    self.team_chips(ui, ctx);
                    self.plan_approval_card(ui, ctx, approval_max_height);
                    self.composer(ui, ctx, editor_max_height);
                });
                background
            });
        self.effort_wave.set_composer_rect(composer.response.rect);
        if let (Some(wave), Some((painter, slot))) = (&wave, composer.inner) {
            painter.with_clip_rect(composer.response.rect).set(slot, wave.clone());
        }
        if (composer.response.rect.bottom() - chat_bounds.bottom()).abs() > 0.5 {
            ctx.request_repaint();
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
        self.sync_home_playground(ctx, has_routing_tab);
        self.home_playground.begin_welcome();
        let conversation_visible = self.paint_conversation_panes(ctx, has_routing_tab, wave);
        self.paint_thinking_fidget(ctx, chat_bounds, composer.response.rect, has_routing_tab);
        let snapshot = self.view.snapshot.as_ref();
        show_approval_details(
            ctx,
            snapshot.and_then(|snapshot| snapshot.approval.as_ref()),
            snapshot.and_then(|snapshot| snapshot.active_permission_mode.as_ref()),
        );
        self.paint_agent_inspection(ctx);
        // 任务交付详情（由实时架构图的任务卡片点击打开）。
        self.paint_task_detail_modal(ctx);
        self.devices(ctx);
        self.settings(ctx);
        self.privacy_modal(ctx);
        self.pending_pairing_modal(ctx);
        // Surface any freshly-loaded Worktree diff and mount its modal.
        if let Some(diff) = self.collaborations.pending_diff.take() {
            self.view.helper_authorization.diff_modal = Some(diff);
        }
        self.paint_worktree_diff_modal(ctx);
        if self.quota_dialog {
            self.paint_quota_dialog(ctx);
        } else {
            self.questions(ctx);
        }
        self.paint_action_dialog(ctx);
        self.paint_cli_import_dialog(ctx);
        self.paint_reference_picker(ctx);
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
        if conversation_visible && self.settings_page.is_none() {
            self.acknowledge_visible_attention(ctx);
        }
        self.paint_in_app_notifications(ctx);
        self.sync_home_playground(ctx, has_routing_tab);
        self.paint_home_playground(
            ctx,
            chat_bounds,
            composer.response.rect.top(),
            has_wave,
            effort_palette,
        );
    }

    fn sync_home_playground(&mut self, ctx: &egui::Context, has_routing_tab: bool) {
        let (tab, split) = self.view.conversation_tabs.visible_panes(has_routing_tab);
        let modal = self.action_dialog.is_some()
            || self.reference_picker.is_some()
            || self.view.agent_inspection.is_some()
            || self.view.helper_authorization.settings_open
            || self.view.helper_authorization.diff_modal.is_some()
            || self.pair_dialog
            || self.privacy_dialog
            || self.quota_dialog
            || self.thumbnails.is_preview_open()
            || self.view.question_form.as_ref().is_some_and(|form| form.open)
            || ctx.memory(|memory| memory.top_modal_layer().is_some());
        #[cfg(not(target_os = "macos"))]
        let modal = modal || self.attachment_picker.is_some();
        let home = self.view.is_new()
            && (tab == ConversationTab::Chat || split.is_some())
            && self.settings_page.is_none()
            && !self.scheduled_tasks.open
            && !modal
            && !egui::Popup::is_any_open(ctx);
        self.home_playground.set_home(home.then_some(self.epoch));
    }

    fn paint_in_app_notifications(&mut self, ctx: &egui::Context) {
        if self.notifications.toasts().is_empty() {
            return;
        }
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let toasts = self.notifications.toasts().to_vec();
        let width = (ctx.content_rect().width() - 32.).clamp(240., 336.);
        let mut hovered_id = None;
        let mut dismissed_id = None;
        let mut open_target: Option<(u64, notifications::NotificationTarget)> = None;

        egui::Area::new(egui::Id::new("in_app_notifications"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_TOP, vec2(-16., TITLE_BAR_HEIGHT + 12.))
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(0., 8.);
                for toast in &toasts {
                    let accent = match toast.kind {
                        notifications::NotificationKind::Approval => palette.approval,
                        notifications::NotificationKind::Question
                        | notifications::NotificationKind::Test => palette.accent,
                    };
                    let mut close_clicked = false;
                    let mut close_hovered = false;
                    let frame = popup(palette, Margin::symmetric(14, 12)).corner_radius(12);
                    let card = frame.show(ui, |ui| {
                        ui.set_width((width - 28.).max(1.));
                        ui.spacing_mut().item_spacing = vec2(6., 4.);
                        ui.horizontal(|ui| {
                            let (icon_rect, _) =
                                ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
                            Icon::Bell.paint(ui.painter(), icon_rect.center(), accent);
                            ui.label(
                                RichText::new(&toast.title)
                                    .size(13.)
                                    .strong()
                                    .color(palette.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let close =
                                    Icon::Close.button(ui, language.text("关闭"), palette.muted);
                                close_clicked = close.clicked();
                                close_hovered = close.hovered();
                            });
                        });
                        if !toast.subtitle.is_empty() {
                            ui.add(
                                Label::new(
                                    RichText::new(&toast.subtitle)
                                        .size(12.)
                                        .color(palette.muted),
                                )
                                .truncate(),
                            );
                        }
                        if !toast.body.is_empty() {
                            ui.add(
                                Label::new(
                                    RichText::new(&toast.body)
                                        .size(12.5)
                                        .color(palette.ink),
                                )
                                .wrap(),
                            );
                        }
                        if toast.target.is_some() {
                            ui.add_space(2.);
                            ui.label(
                                RichText::new(language.text("点击前往会话"))
                                    .size(11.5)
                                    .color(accent),
                            );
                        }
                    });
                    let pointer_in_card = ui.rect_contains_pointer(card.response.rect);
                    if pointer_in_card {
                        hovered_id = Some(toast.id);
                        ui.painter().rect_stroke(
                            card.response.rect,
                            12.,
                            Stroke::new(1., accent),
                            StrokeKind::Inside,
                        );
                        if !close_hovered && toast.target.is_some() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                    }
                    if close_clicked {
                        dismissed_id = Some(toast.id);
                    } else if !close_hovered
                        && pointer_in_card
                        && ui.input(|input| input.pointer.primary_clicked())
                    {
                        if let Some(target) = &toast.target {
                            open_target = Some((toast.id, target.clone()));
                        } else {
                            dismissed_id = Some(toast.id);
                        }
                    }
                }
            });

        if let Some(id) = dismissed_id {
            self.notifications.dismiss_toast(id);
        }
        if let Some((id, target)) = open_target {
            self.notifications.dismiss_toast(id);
            self.open_notification_target(ctx, target);
        }
        self.notifications.prune_expired(Instant::now(), hovered_id);
        if !self.notifications.toasts().is_empty() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn chat_pane(&mut self, ui: &mut Ui, ctx: &egui::Context) -> bool {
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
        self.team_sub_tab_bar(ui, ctx);

        // In team grid mode the whole remaining area belongs to the custom grid:
        // every slot manages its own ScrollArea instead of being squeezed into the
        // single centered column below.
        let grid_mode = self.team_workspace.layout != TeamLayoutMode::Single
            && self.team_workspace.tabs.len() > 1;
        let org_chart_single = !empty
            && self.team_workspace.layout == TeamLayoutMode::Single
            && self.team_workspace.focused == TeamTabId::OrgChart;

        if grid_mode && !empty {
            self.paint_team_grid(ui, ctx);
        } else if org_chart_single {
            // Give the live chart a wide canvas instead of the narrow chat column.
            egui::ScrollArea::vertical()
                .id_salt("live org chart canvas")
                .scroll_source(SCROLL_SOURCE)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(16.);
                    centered(ui, 1120., |ui| {
                        self.paint_team_pane(ui, TeamTabId::OrgChart);
                    });
                    ui.add_space(24.);
                });
        } else {
            let welcome_offset = (ui.available_height() * 0.375 - 51.).max(0.);
            let reset_scroll = std::mem::take(&mut self.view.reset_chat_scroll);
            // 定位任务轮次的那一帧必须关掉「跟随最新」，否则 scroll_to_rect
            // 会被 stick_to_bottom 立刻拉回底部。
            let locating_task = match &self.team_workspace.focused {
                TeamTabId::Member(id) => self
                    .team_workspace
                    .members
                    .get(id)
                    .is_some_and(|member| member.pending_scroll_task.is_some()),
                _ => false,
            };
            let _chat = show_chat_scroll(
                ui,
                self.epoch,
                reset_scroll,
                (!empty || !self.view.outgoing.is_empty()) && !locating_task,
                |ui| {
                    if empty {
                        ui.add_space(welcome_offset);
                        centered(ui, 450., |ui| self.new_session_welcome(ui));
                        if !self.view.outgoing.is_empty() {
                            ui.add_space(20.);
                            centered(ui, COLUMN, |ui| {
                                self.render_outgoing(ui, &ConversationModels::default());
                            });
                        }
                    } else {
                        ui.add_space(24.);
                        centered(ui, COLUMN, |ui| {
                            let tab = self.team_workspace.focused.clone();
                            self.paint_team_pane(ui, tab);
                        });
                    }
                    #[cfg(target_os = "windows")]
                    visualization::inline::scroll_chat(ui);
                    ui.add_space(20.);
                    if std::mem::take(&mut self.view.reveal_outgoing) {
                        ui.scroll_to_cursor(Some(Align::Max));
                    }
                },
            );
        }
        if let Some(path) = self.chat_menu.show(ui) {
            let cwd = self
                .view
                .session
                .as_ref()
                .map_or_else(|| self.folder.clone(), |session| session.cwd.clone());
            self.files.open(ctx, path, &cwd);
        }
        // The conversation is "visible" once its transcript is rendered; acknowledging
        // unread replies must not require the scroll view to sit exactly at the bottom,
        // otherwise opening a session and scrolling up leaves the unread dot in place.
        !empty
    }

    fn routing_pane(&self, ui: &mut Ui) {
        ui.scope_builder(egui::UiBuilder::new().id(("routing pane", self.epoch)), |ui| {
            egui::ScrollArea::vertical()
                .scroll_source(SCROLL_SOURCE)
                .id_salt("routing scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(24.);
                    centered(ui, COLUMN, |ui| self.render_routing_monitor(ui));
                    ui.add_space(20.);
                });
        });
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
                        < 610.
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
                if self.view.id.is_some() {
                    let bound_team = self
                        .view
                        .id
                        .as_deref()
                        .and_then(|sid| self.effective_team_id(self.view.target_provider, Some(sid)))
                        .and_then(|team_id| {
                            self.collaborations
                                .team_by_id(&team_id)
                                .map(|team| team.name.clone())
                        });
                    let takeover_label = bound_team
                        .clone()
                        .unwrap_or_else(|| language.text("团队接管").to_owned());
                    let takeover_active = bound_team.is_some();
                    let takeover_trigger = header_action(
                        ui,
                        Icon::Team,
                        (!compact).then_some(takeover_label.as_str()),
                        if takeover_active {
                            language.text("当前会话已由团队接管")
                        } else {
                            language.text("团队接管")
                        },
                        takeover_active,
                        takeover_active,
                    );
                    egui::Popup::menu(&takeover_trigger)
                        .frame(popup(palette, Margin::same(8)))
                        .show(|ui| {
                            ui.set_width(224.);
                            self.team_takeover_menu(ui, ctx);
                        });

                    let trigger = Icon::More.button(ui, language.text("会话操作"), palette.muted);
                    egui::Popup::menu(&trigger)
                        .frame(popup(palette, Margin::same(8)))
                        .show(|ui| {
                            ui.set_width(204.);
                            self.session_action_menu(ui, ctx);
                        });
                }
                if self.view.title.is_some() && !compact {
                    ui.add(AtomLayout::new((
                        provider_logo(ui, self.view.provider),
                        RichText::new(self.view.provider.label())
                            .color(palette.muted)
                            .size(11.5),
                    )));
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
        if has_routing_tab {
            if self.view.conversation_tabs.routing_side.is_none() {
                self.conversation_tabs(ui, None);
            }
            return;
        }
        let title = self
            .view
            .title
            .as_deref()
            .unwrap_or(self.language.text("工作台"));
        let text_width = (ui.available_width() - 24.).max(0.);
        ui.scope(|ui| {
            ui.set_max_width(text_width);
            ui.add(Label::new(RichText::new(title).size(13.)).truncate())
                .on_hover_text(title);
        });
    }

}
