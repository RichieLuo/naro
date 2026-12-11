//! Phase 3A/3B team UI: the dynamic sub-tab bar, the single-focus member pane,
//! and the 3B custom split/grid engine (`paint_team_grid`).
//!
//! The bar only appears when the current conversation is a team session that has
//! actually dispatched at least one member (plan B — no dispatch, no tab). Each
//! tab drives `self.team_workspace.focused`; the member pane renders the member's
//! full stream through the shared `render_conversation_stream` renderer. In grid
//! mode every slot owns an independent `ScrollArea` while the single fixed composer
//! at the bottom keeps following the focused slot.

use super::live_org_chart::{LiveOrgChartAction, render_live_org_chart};
use super::*;
use crate::{
    desktop::team_workspace::{
        MemberPaneState, TaskDetailModalState, TaskLocator, TaskScrollContext, TeamLayoutMode,
        TeamTabId,
    },
    service::QuestionRequest,
};
use super::live_org_chart::task_status_label;
use super::teams::status_pill;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MemberStatusKind {
    Working,
    Reworking,
    Waiting,
    Failed,
    Completed,
    Idle,
}

impl MemberStatusKind {
    fn label(self) -> &'static str {
        match self {
            Self::Working => "工作中",
            Self::Reworking => "返工中",
            Self::Waiting => "待处理",
            Self::Failed => "异常",
            Self::Completed => "已完成",
            Self::Idle => "空闲",
        }
    }
}

fn member_status(member: &MemberPaneState) -> (MemberStatusKind, &'static str) {
    let live = matches!(member.status.as_str(), "starting" | "running")
        || member.direct_run_id.is_some();
    if live && member.rework_count > 0 {
        return (MemberStatusKind::Reworking, MemberStatusKind::Reworking.label());
    }
    if live {
        return (MemberStatusKind::Working, MemberStatusKind::Working.label());
    }
    if matches!(
        member.status.as_str(),
        "waiting_approval" | "waiting_user" | "waiting_answer"
    ) || member.approval.is_some()
        || member.question.is_some()
        || member
            .live_snapshot()
            .is_some_and(|snapshot| snapshot.approval.is_some() || snapshot.question.is_some())
    {
        return (MemberStatusKind::Waiting, MemberStatusKind::Waiting.label());
    }
    if matches!(member.status.as_str(), "failed" | "circuit_broken") {
        return (MemberStatusKind::Failed, MemberStatusKind::Failed.label());
    }
    if member.status == "completed" {
        return (MemberStatusKind::Completed, MemberStatusKind::Completed.label());
    }
    (MemberStatusKind::Idle, MemberStatusKind::Idle.label())
}

pub(super) fn status_color(kind: MemberStatusKind, palette: Palette) -> Color32 {
    match kind {
        MemberStatusKind::Working | MemberStatusKind::Reworking => palette.accent,
        MemberStatusKind::Waiting => palette.approval,
        MemberStatusKind::Failed => palette.danger,
        MemberStatusKind::Completed => palette.online,
        MemberStatusKind::Idle => palette.muted,
    }
}

/// Map a `LiveOrg*` status onto the shared status colour vocabulary.
///
/// `failed` always wins (red); approval/question states use the amber
/// attention colour; dependency waits stay neutral so they are not mistaken
/// for a blocked approval.
pub(super) fn org_status_kind(status: &str, needs_attention: bool) -> MemberStatusKind {
    if status == "failed" {
        return MemberStatusKind::Failed;
    }
    if matches!(status, "waiting_approval" | "waiting_user") || needs_attention {
        return MemberStatusKind::Waiting;
    }
    match status {
        "working" => MemberStatusKind::Working,
        "reworking" => MemberStatusKind::Reworking,
        "completed" => MemberStatusKind::Completed,
        "waiting_deps" | "ready" => MemberStatusKind::Idle,
        _ => MemberStatusKind::Idle,
    }
}

/// Status of the 「团队架构」 tab, shared by the sub-tab bar and the slot title
/// bar so both always read the same semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OrgTabStatus {
    /// At least one role needs a human decision.
    Waiting,
    /// The whole team run finished.
    Completed,
    /// `count` roles are genuinely executing right now.
    Working(usize),
    /// Roles exist but nobody is executing (wave gap, Master summarising, …).
    Coordinating,
    /// No roles have been planned/dispatched yet.
    Planning,
}

/// Resolve the 「团队架构」 tab status from a live org snapshot.
///
/// Only roles that are truly executing (`working` / `reworking`) count as
/// active; the raw `roles.len()` used to over-report every role as busy while
/// members were actually waiting on dependencies or between waves.
fn org_tab_status(org: Option<&crate::orchestration::LiveTeamOrg>) -> OrgTabStatus {
    let Some(org) = org else {
        return OrgTabStatus::Planning;
    };
    if org.roles.iter().any(|role| role.needs_attention) {
        return OrgTabStatus::Waiting;
    }
    if org.stage == "completed" {
        return OrgTabStatus::Completed;
    }
    let active = org
        .roles
        .iter()
        .filter(|r| matches!(r.status.as_str(), "working" | "reworking"))
        .count();
    if active > 0 {
        OrgTabStatus::Working(active)
    } else if !org.roles.is_empty() {
        OrgTabStatus::Coordinating
    } else {
        OrgTabStatus::Planning
    }
}

fn member_agents(transcript: &Transcript, snapshot: Option<&Snapshot>) -> Vec<Agent> {
    let history = transcript
        .messages
        .iter()
        .rev()
        .flat_map(|message| &message.work.agents);
    let live = snapshot.into_iter().flat_map(|snapshot| {
        snapshot
            .follow_ups
            .iter()
            .rev()
            .map(|reply| &reply.work)
            .chain(std::iter::once(&snapshot.work))
            .flat_map(|work| &work.agents)
    });
    agents::merge_agents(
        live.chain(transcript.agents.iter().flatten())
            .chain(history),
    )
}

fn member_heading(ui: &mut Ui, name: &str, palette: Palette) -> AtomLayoutResponse {
    let heading = AtomLayout::new((
        Icon::Agent.atom(),
        RichText::new(name).strong().size(12.5).color(palette.ink),
    ))
    .gap(7.)
    .show(ui);
    Icon::Agent.paint_in(ui, &heading, palette.muted);
    heading
}

/// Gap between two grid slots (and the draggable divider thickness).
const TEAM_GAP: f32 = 6.;

/// Compute the visible slot rects and the draggable divider handles for a layout.
/// Divider handles are `(rect, vertical)` where `vertical` means it resizes the
/// horizontal split (`split_x`).
fn team_grid_geometry(
    bounds: Rect,
    layout: TeamLayoutMode,
    split_x: f32,
    split_y: f32,
) -> (Vec<Rect>, Vec<(Rect, bool)>) {
    let sx = split_x.clamp(0.22, 0.78);
    let sy = split_y.clamp(0.22, 0.78);
    let mut rects = Vec::new();
    let mut dividers: Vec<(Rect, bool)> = Vec::new();
    match layout {
        TeamLayoutMode::Single => rects.push(bounds),
        TeamLayoutMode::SplitHorizontal => {
            let w = (bounds.width() - TEAM_GAP).max(1.);
            let x = bounds.left() + w * sx;
            rects.push(bounds.with_max_x(x));
            rects.push(bounds.with_min_x(x + TEAM_GAP));
            dividers.push((Rect::from_x_y_ranges(x..=(x + TEAM_GAP), bounds.y_range()), true));
        }
        TeamLayoutMode::SplitVertical => {
            let h = (bounds.height() - TEAM_GAP).max(1.);
            let y = bounds.top() + h * sy;
            rects.push(bounds.with_max_y(y));
            rects.push(bounds.with_min_y(y + TEAM_GAP));
            dividers.push((Rect::from_x_y_ranges(bounds.x_range(), y..=(y + TEAM_GAP)), false));
        }
        TeamLayoutMode::GridFour => {
            let w = (bounds.width() - TEAM_GAP).max(1.);
            let h = (bounds.height() - TEAM_GAP).max(1.);
            let x = bounds.left() + w * sx;
            let y = bounds.top() + h * sy;
            rects.push(Rect::from_min_max(bounds.min, egui::pos2(x, y)));
            rects.push(Rect::from_min_max(
                egui::pos2(x + TEAM_GAP, bounds.top()),
                egui::pos2(bounds.right(), y),
            ));
            rects.push(Rect::from_min_max(
                egui::pos2(bounds.left(), y + TEAM_GAP),
                egui::pos2(x, bounds.bottom()),
            ));
            rects.push(Rect::from_min_max(egui::pos2(x + TEAM_GAP, y + TEAM_GAP), bounds.max));
            dividers.push((Rect::from_x_y_ranges(x..=(x + TEAM_GAP), bounds.y_range()), true));
            dividers.push((Rect::from_x_y_ranges(bounds.x_range(), y..=(y + TEAM_GAP)), false));
        }
        TeamLayoutMode::GridThree => {
            let w = (bounds.width() - TEAM_GAP).max(1.);
            let x = bounds.left() + w * sx;
            let right_col = bounds.with_min_x(x + TEAM_GAP);
            let rh = (right_col.height() - TEAM_GAP).max(1.);
            let y = right_col.top() + rh * sy;
            rects.push(bounds.with_max_x(x));
            rects.push(right_col.with_max_y(y));
            rects.push(right_col.with_min_y(y + TEAM_GAP));
            dividers.push((Rect::from_x_y_ranges(x..=(x + TEAM_GAP), bounds.y_range()), true));
            dividers.push((
                Rect::from_x_y_ranges(right_col.x_range(), y..=(y + TEAM_GAP)),
                false,
            ));
        }
    }
    (rects, dividers)
}

const TEAM_LAYOUT_OPTIONS: [(TeamLayoutMode, [&str; 3]); 5] = [
    (TeamLayoutMode::Single, ["单屏", "Single pane", "単一ペイン"]),
    (
        TeamLayoutMode::SplitHorizontal,
        ["左右分屏", "Side by side", "左右に分割"],
    ),
    (
        TeamLayoutMode::SplitVertical,
        ["上下分屏", "Stacked panes", "上下に分割"],
    ),
    (
        TeamLayoutMode::GridThree,
        ["三格分屏", "Three panes", "3 ペイン"],
    ),
    (
        TeamLayoutMode::GridFour,
        ["四宫格", "Four panes", "4 ペイン"],
    ),
];
const TEAM_LAYOUT_BUTTON_SIZE: egui::Vec2 = vec2(28., 24.);
pub(super) const TEAM_LAYOUT_BUTTON_GAP: f32 = 3.;
pub(super) const THIN_SCROLL_CLEARANCE: f32 = 5.;

pub(super) fn thin_team_scroll_style(ui: &mut Ui) {
    ui.spacing_mut().scroll = egui::style::ScrollStyle {
        bar_width: 3.,
        floating_width: 3.,
        bar_inner_margin: 1.,
        bar_outer_margin: 0.,
        handle_min_length: 24.,
        active_handle_opacity: 0.20,
        interact_handle_opacity: 0.35,
        ..egui::style::ScrollStyle::floating()
    };
}

fn team_tab_scroll_target(
    offset: f32,
    max_scroll: f32,
    delta: egui::Vec2,
    shift: bool,
) -> (f32, bool) {
    let map_vertical = !shift && delta.y.abs() > delta.x.abs();
    let delta = if map_vertical { delta.y } else { delta.x };
    ((offset - delta).clamp(0., max_scroll.max(0.)), map_vertical)
}

fn team_tab_scroll(ui: &mut Ui, paint_tabs: impl FnOnce(&mut Ui)) {
    thin_team_scroll_style(ui);
    let scroll = egui::ScrollArea::horizontal()
        .id_salt("team sub-tabs")
        .min_scrolled_width(0.)
        .scroll_source(egui::scroll_area::ScrollSource {
            mouse_wheel: false,
            ..SCROLL_SOURCE
        })
        .show(ui, |ui| {
            ui.vertical(|ui| {
                paint_tabs(ui);
                ui.add_space(THIN_SCROLL_CLEARANCE);
            });
        });
    if !ui.rect_contains_pointer(scroll.inner_rect) || ui.ctx().dragged_id().is_some() {
        return;
    }
    // Use egui's smoothed input so a raw wheel event is never counted a second
    // time during its smoothing tail. Shift input is already horizontal here.
    let (delta, shift) = ui.input(|input| (input.smooth_scroll_delta, input.modifiers.shift));
    let max_scroll = scroll.content_size.x - scroll.inner_rect.width();
    let mut state = scroll.state;
    let (target, mapped_vertical) = team_tab_scroll_target(state.offset.x, max_scroll, delta, shift);
    if target != state.offset.x {
        state.offset.x = target;
        state.store(ui.ctx(), scroll.id);
        ui.input_mut(|input| {
            input.smooth_scroll_delta.x = 0.;
            if mapped_vertical {
                input.smooth_scroll_delta.y = 0.;
            }
        });
        ui.ctx().request_repaint();
    }
}

pub(super) fn team_icon_button(
    ui: &mut Ui,
    selected: bool,
    text: &str,
    paint_icon: impl FnOnce(&egui::Painter, egui::Pos2, Color32),
) -> bool {
    let palette = Palette::of(ui);
    let (rect, response) = ui.allocate_exact_size(TEAM_LAYOUT_BUTTON_SIZE, egui::Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::RadioButton, response.enabled(), selected, text)
    });
    if ui.is_rect_visible(rect) {
        let (fill, color) = if selected {
            (palette.accent, palette.on_accent)
        } else if response.hovered() {
            (palette.soft, palette.ink)
        } else {
            (palette.canvas, palette.muted)
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            7.,
            fill,
            Stroke::new(1., if selected { palette.accent } else { palette.line }),
            StrokeKind::Inside,
        );
        paint_icon(painter, rect.center(), color);
    }
    response.on_hover_text(text).clicked()
}

/// Compact layout mode switcher (single / split / grid).
fn team_layout_switcher(ui: &mut Ui, current: TeamLayoutMode) -> Option<TeamLayoutMode> {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let language = Language::in_ui(ui);
        let mut clicked = None;
        ui.spacing_mut().item_spacing.x = TEAM_LAYOUT_BUTTON_GAP;
        // Place the rightmost button first in the right-to-left layout.
        for (mode, [label, english, japanese]) in TEAM_LAYOUT_OPTIONS.into_iter().rev() {
            let selected = current == mode;
            let text = language.text(label);
            // The shared catalog has no entries for these desktop-only labels.
            let text = match language {
                Language::English if text == label => english,
                Language::Japanese if text == label => japanese,
                _ => text,
            };
            if team_icon_button(ui, selected, text, |painter, center, color| {
                paint_team_layout_icon(painter, center, mode, color);
            }) {
                clicked = Some(mode);
            }
        }
        clicked
    })
    .inner
}

fn paint_team_layout_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    mode: TeamLayoutMode,
    color: Color32,
) {
    let window = Rect::from_center_size(center, vec2(14., 12.));
    let stroke = Stroke::new(1.25, color);
    // egui pixel-aligns centered rectangle strokes and axis-aligned segments.
    painter.rect_stroke(window, 2., stroke, StrokeKind::Middle);
    let vertical = || painter.line_segment([window.center_top(), window.center_bottom()], stroke);
    let horizontal = |left| {
        painter.line_segment([egui::pos2(left, center.y), window.right_center()], stroke)
    };
    match mode {
        TeamLayoutMode::Single => {}
        TeamLayoutMode::SplitHorizontal => {
            vertical();
        }
        TeamLayoutMode::SplitVertical => {
            horizontal(window.left());
        }
        TeamLayoutMode::GridThree => {
            vertical();
            horizontal(center.x);
        }
        TeamLayoutMode::GridFour => {
            vertical();
            horizontal(window.left());
        }
    }
}

impl Desktop {
    /// Render the horizontal sub-tab bar above the conversation, only for team
    /// sessions that have dispatched at least one member. The right side carries
    /// the compact layout switcher (hidden when there is a single tab).
    pub(super) fn team_sub_tab_bar(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.view.is_new() || self.team_workspace.tabs.len() <= 1 {
            return;
        }
        ui.add_space(4.);
        ui.horizontal(|ui| {
            let tabs = self.team_workspace.tabs.clone();
            let button_count = TEAM_LAYOUT_OPTIONS.len() as f32;
            let reserved = button_count * TEAM_LAYOUT_BUTTON_SIZE.x
                + (button_count - 1.) * TEAM_LAYOUT_BUTTON_GAP
                + ui.spacing().item_spacing.x;
            let tabs_width = (ui.available_width() - reserved).max(1.);
            ui.allocate_ui_with_layout(
                vec2(tabs_width, 28. + THIN_SCROLL_CLEARANCE),
                Layout::left_to_right(Align::Center),
                |ui| {
                    team_tab_scroll(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.;
                            for tab in tabs {
                                let selected = self.team_workspace.focused == tab;
                                let response = match &tab {
                                    TeamTabId::Manager => {
                                        let working = self.view.run.is_some()
                                            || self
                                                .team_workspace
                                                .members
                                                .values()
                                                .any(MemberPaneState::is_live);
                                        let (kind, label) = if working {
                                            (MemberStatusKind::Working, MemberStatusKind::Working.label())
                                        } else {
                                            (MemberStatusKind::Idle, MemberStatusKind::Idle.label())
                                        };
                                        let name = self
                                            .team_manager_name()
                                            .unwrap_or_else(|| "Master".to_owned());
                                        team_sub_tab(
                                            ui,
                                            Some(self.view.provider),
                                            &name,
                                            kind,
                                            label,
                                            selected,
                                        )
                                    }
                                    TeamTabId::OrgChart => {
                                        let language = Language::in_ui(ui);
                                        let (kind, label) =
                                            match org_tab_status(self.team_org_chart().as_ref()) {
                                                OrgTabStatus::Waiting => (
                                                    MemberStatusKind::Waiting,
                                                    language.text("待处理").to_owned(),
                                                ),
                                                OrgTabStatus::Completed => (
                                                    MemberStatusKind::Completed,
                                                    language.text("已完成").to_owned(),
                                                ),
                                                OrgTabStatus::Working(active) => (
                                                    MemberStatusKind::Working,
                                                    language.format(
                                                        "{count} 执行中",
                                                        &[("count", &active.to_string())],
                                                    ),
                                                ),
                                                OrgTabStatus::Coordinating => (
                                                    MemberStatusKind::Idle,
                                                    language.text("协调中").to_owned(),
                                                ),
                                                OrgTabStatus::Planning => (
                                                    MemberStatusKind::Idle,
                                                    language.text("规划中").to_owned(),
                                                ),
                                            };
                                        team_sub_tab(ui, None, language.text("团队架构"), kind, &label, selected)
                                    }
                                    TeamTabId::Member(dispatch_id) => {
                                        match self.team_workspace.members.get(dispatch_id) {
                                            Some(member) => {
                                                let (kind, label) = member_status(member);
                                                team_sub_tab(
                                                    ui,
                                                    Some(member.provider),
                                                    &member.member_name,
                                                    kind,
                                                    label,
                                                    selected,
                                                )
                                            }
                                            None => team_sub_tab(
                                                ui,
                                                None,
                                                "成员",
                                                MemberStatusKind::Idle,
                                                "空闲",
                                                selected,
                                            ),
                                        }
                                    }
                                };
                                response.dnd_set_drag_payload((self.epoch, tab.clone()));
                                if response.clicked() {
                                    if self.team_workspace.layout == TeamLayoutMode::Single {
                                        self.team_workspace.focus(tab.clone());
                                    } else {
                                        // Bring the clicked tab into the previously-focused
                                        // slot (swap if it already lives elsewhere).
                                        let old_focused = self.team_workspace.focused.clone();
                                        let index = self
                                            .team_workspace
                                            .slot_of(&old_focused)
                                            .unwrap_or(0);
                                        self.team_workspace.assign_slot(index, tab.clone());
                                    }
                                    if let TeamTabId::Member(dispatch_id) = tab
                                        && let Some(member) =
                                            self.team_workspace.members.get(&dispatch_id)
                                    {
                                        self.load_models(ctx, member.provider, false);
                                    }
                                    ctx.request_repaint();
                                }
                            }
                        });
                    });
                },
            );
            if let Some(mode) = team_layout_switcher(ui, self.team_workspace.layout) {
                self.team_workspace.set_layout(mode);
                ctx.request_repaint();
            }
        });
        ui.add_space(4.);
    }

    fn team_manager_name(&self) -> Option<String> {
        let conv_id = self.view.id.as_deref()?;
        let snapshot = self
            .collaborations
            .run_for_conversation(self.view.provider, conv_id)?;
        snapshot.team.as_ref().and_then(|team| {
            crate::desktop::collaboration::Collaborations::manager_of(team)
                .map(|manager| manager.name.clone())
        })
    }

    /// A human-readable label for a tab, used by the slot swap dropdowns.
    fn team_tab_display_label(&self, tab: &TeamTabId) -> String {
        match tab {
            TeamTabId::Manager => self.team_manager_name().unwrap_or_else(|| "Master".to_owned()),
            TeamTabId::OrgChart => "团队架构".to_owned(),
            TeamTabId::Member(id) => self
                .team_workspace
                .members
                .get(id)
                .map(|m| {
                    if m.member_name.trim().is_empty() {
                        m.title.clone()
                    } else {
                        m.member_name.clone()
                    }
                })
                .unwrap_or_else(|| "成员".to_owned()),
        }
    }

    /// Render the live organisation chart and apply any node interaction.
    fn paint_org_chart_tab(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(org) = self.team_org_chart() else {
            ui.label(
                RichText::new(Language::in_ui(ui).text("当前会话暂无团队架构"))
                    .color(Palette::of(ui).muted)
                    .size(12.),
            );
            return;
        };
        let language = Language::in_ui(ui);
        let expanded = self.team_workspace.expanded_org_roles.clone();
        if let Some(action) = render_live_org_chart(
            ui,
            &org,
            language,
            self.team_workspace.org_chart_orientation,
            &expanded,
            &self.team_workspace.org_return_pulses,
            &self.team_workspace.org_task_return_pulses,
        ) {
            match action {
                LiveOrgChartAction::Manager => {
                    self.team_workspace.reveal_tab(TeamTabId::Manager);
                }
                LiveOrgChartAction::SetOrientation(orientation) => {
                    self.team_workspace.org_chart_orientation = orientation;
                }
                LiveOrgChartAction::ToggleExpand(member_id) => {
                    self.team_workspace.toggle_org_role_expanded(&member_id);
                }
                LiveOrgChartAction::Task {
                    dispatch_id,
                    member_id,
                    role_name,
                    task,
                } => {
                    self.team_workspace.task_detail_modal = Some(TaskDetailModalState {
                        dispatch_id,
                        member_id,
                        role_name,
                        task,
                    });
                }
                LiveOrgChartAction::Role {
                    dispatch_id,
                    member_id: _,
                    name,
                } => {
                    if let Some(dispatch_id) = dispatch_id {
                        self.team_workspace.reveal_member_tab(dispatch_id);
                    } else {
                        self.note = Some(language.format(
                            "角色「{name}」正在等待前置任务完成后派发",
                            &[("name", &name)],
                        ));
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    /// 「任务交付详情」弹窗。由任务卡片点击打开，提供交付摘要、说明、依赖、
    /// 改动文件清单，以及一键跳进该角色会话定位对应派发轮次的入口。
    pub(super) fn paint_task_detail_modal(&mut self, ctx: &egui::Context) {
        let Some(detail) = self.team_workspace.task_detail_modal.take() else {
            return;
        };
        let palette = Palette::from_context(ctx);
        let screen = ctx.content_rect();
        let mut locate: Option<(Option<String>, TaskLocator)> = None;
        let modal = egui::Modal::new(egui::Id::new("naro task delivery detail"))
            .frame(popup(palette, Margin::same(20)).corner_radius(16))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                let language = Language::in_ui(ui);
                ui.set_width((screen.width() - 72.).clamp(240., 520.));

                // 顶部：标题 + 状态胶囊 + 归属角色与 task_id。
                let close = ui
                    .horizontal(|ui| {
                        ui.label(
                            RichText::new(language.text("任务交付详情"))
                                .strong()
                                .size(17.)
                                .color(palette.ink),
                        );
                        let kind = org_status_kind(&detail.task.status, false);
                        status_pill(
                            ui,
                            task_status_label(language, &detail.task.status),
                            palette.tint,
                            status_color(kind, palette),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            Icon::Close
                                .button(ui, language.text("关闭"), palette.muted)
                                .clicked()
                        })
                        .inner
                    })
                    .inner;
                ui.add(
                    Label::new(
                        RichText::new(&detail.task.title)
                            .strong()
                            .size(14.5)
                            .color(palette.ink),
                    )
                    .wrap(),
                );
                ui.label(
                    RichText::new(format!("{} · {}", detail.role_name, detail.task.task_id))
                        .size(11.5)
                        .color(palette.muted),
                )
                .on_hover_text(format!("{} · {}", detail.role_name, detail.member_id));

                let height = (screen.height() * 0.62).clamp(180., 460.);
                egui::ScrollArea::vertical()
                    .id_salt(("task delivery detail", &detail.task.task_id))
                    .scroll_source(SCROLL_SOURCE)
                    .max_height(height)
                    .min_scrolled_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // 前置依赖。
                        if !detail.task.deps_titles.is_empty() {
                            ui.add_space(10.);
                            ui.label(
                                RichText::new(language.text("前置依赖"))
                                    .strong()
                                    .size(12.)
                                    .color(palette.ink),
                            );
                            ui.add(
                                Label::new(
                                    RichText::new(detail.task.deps_titles.join("、"))
                                        .size(12.)
                                        .color(palette.muted),
                                )
                                .wrap(),
                            );
                        }

                        // 任务说明：柔和底框。
                        if let Some(spec) = detail
                            .task
                            .spec
                            .as_deref()
                            .filter(|spec| !spec.trim().is_empty())
                        {
                            ui.add_space(10.);
                            egui::Frame::new()
                                .fill(palette.soft)
                                .corner_radius(8)
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(language.text("任务说明"))
                                            .size(11.)
                                            .color(palette.muted),
                                    );
                                    ui.add(
                                        Label::new(RichText::new(spec).size(12.).color(palette.ink))
                                            .wrap(),
                                    );
                                });
                        }

                        // 交付摘要；未完成时给出当前阶段提示。
                        ui.add_space(10.);
                        ui.label(
                            RichText::new(language.text("交付摘要"))
                                .strong()
                                .size(12.)
                                .color(palette.ink),
                        );
                        if let Some(summary) = detail
                            .task
                            .result_summary
                            .as_deref()
                            .filter(|summary| !summary.trim().is_empty())
                        {
                            ui.add(
                                Label::new(RichText::new(summary).size(12.).color(palette.ink))
                                    .wrap(),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!(
                                    "{}：{}",
                                    language.text("当前阶段"),
                                    task_status_label(language, &detail.task.status)
                                ))
                                .size(12.)
                                .color(palette.muted),
                            );
                        }

                        // 改动文件清单：等宽逐行展示。
                        if !detail.task.files_modified.is_empty() {
                            ui.add_space(10.);
                            ui.label(
                                RichText::new(language.text("改动文件"))
                                    .strong()
                                    .size(12.)
                                    .color(palette.ink),
                            );
                            egui::Frame::new()
                                .fill(palette.soft)
                                .corner_radius(8)
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    for file in &detail.task.files_modified {
                                        ui.label(
                                            RichText::new(file)
                                                .monospace()
                                                .size(11.5)
                                                .color(palette.ink),
                                        );
                                    }
                                });
                        }
                    });

                ui.add_space(12.);
                ui.separator();
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    let enabled = detail.dispatch_id.is_some();
                    let clicked = ui
                        .add_enabled(
                            enabled,
                            Button::new(
                                RichText::new(language.text("在会话中定位此任务"))
                                    .size(12.5)
                                    .strong(),
                            )
                            .corner_radius(7)
                            .min_size(vec2(64., 28.)),
                        )
                        .clicked();
                    if clicked {
                        locate = Some((
                            detail.dispatch_id.clone(),
                            TaskLocator {
                                task_id: detail.task.task_id.clone(),
                                title: detail.task.title.clone(),
                            },
                        ));
                    }
                    if ui
                        .add(Button::new(RichText::new(language.text("关闭")).size(12.5)))
                        .clicked()
                    {
                        locate = None;
                    }
                });
                if detail.dispatch_id.is_none() {
                    let message = match detail.task.status.as_str() {
                        "waiting_deps" | "ready" | "pending" => {
                            "该任务尚未派发，正等待前置任务完成"
                        }
                        _ => "暂无可定位的成员会话记录",
                    };
                    ui.label(
                        RichText::new(language.text(message))
                            .size(11.)
                            .color(palette.muted),
                    );
                }
                close
            });
        // 遮罩点击 / ESC / 关闭按钮都会让 state 因 take() 在本帧被丢弃；
        // 只有「在会话中定位此任务」按钮才需要额外的定位联动。
        let _ = (modal.inner, modal.should_close());
        if let Some((dispatch_id, locator)) = locate {
            self.locate_task_in_conversation(ctx, dispatch_id, locator);
        }
    }

    /// Render the focused member pane. Falls back to the manager conversation for
    /// `TeamTabId::Manager` (single mode only; grids use `paint_team_grid`).
    pub(super) fn paint_team_pane(&mut self, ui: &mut Ui, tab: TeamTabId) {
        let TeamTabId::Member(dispatch_id) = tab else {
            if tab == TeamTabId::OrgChart {
                let ctx = ui.ctx().clone();
                self.paint_org_chart_tab(ui, &ctx);
            } else {
                self.conversation(ui);
            }
            return;
        };
        let Some(member) = self.team_workspace.members.get(&dispatch_id).cloned() else {
            let palette = Palette::of(ui);
            let message = if !self.collaborations.runs_loaded && !self.collaborations.access_revoked
            {
                "正在读取成员会话…"
            } else {
                "该成员已清空"
            };
            ui.label(
                RichText::new(Language::in_ui(ui).text(message))
                    .color(palette.muted)
                    .size(13.),
            );
            return;
        };
        let name = member.member_name.clone();
        let title = member.title.clone();
        let provider = member.provider;
        let model_label = self.member_model_label(&member);
        let (status_kind, status_label) = member_status(&member);
        let branch = member.worktree_branch.clone();
        let rework = member.rework_count;
        let error = member.error.clone();

        let back = self.paint_member_info_bar(
            ui,
            &name,
            &title,
            provider,
            &model_label,
            status_kind,
            status_label,
            branch.as_deref(),
            rework,
            error.as_deref(),
        );
        if back {
            self.team_workspace.focus(TeamTabId::Manager);
            ui.ctx().request_repaint();
            return;
        }

        let ctx = ui.ctx().clone();
        self.paint_member_actions(ui, &ctx, &dispatch_id);
        self.paint_member_stream(ui, &member);
        // Approval / question cards are part of the chat timeline: they must be
        // painted below the newest bubble, never above it.
        self.paint_member_approval_question(ui, &ctx, &dispatch_id);
        if self
            .team_workspace
            .members
            .get_mut(&dispatch_id)
            .is_some_and(|member| std::mem::take(&mut member.reveal_bottom))
        {
            ui.scroll_to_cursor(Some(Align::Max));
        }
    }

    /// Paint the 3B multi-slot grid, filling the whole remaining chat area so every
    /// slot manages its own `ScrollArea` and uses the full screen width/height.
    pub(super) fn paint_team_grid(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let bounds = ui.available_rect_before_wrap();
        let slots = self.team_workspace.slots.clone();
        let focused = self.team_workspace.focused.clone();
        let (rects, dividers) = team_grid_geometry(
            bounds,
            self.team_workspace.layout,
            self.team_workspace.split_x,
            self.team_workspace.split_y,
        );

        // Draggable dividers (adjust split_x / split_y).
        for (index, (div_rect, vertical)) in dividers.iter().enumerate() {
            let id = ui.id().with(("team divider", index));
            let response = ui
                .interact(*div_rect, id, egui::Sense::drag())
                .on_hover_and_drag_cursor(if *vertical {
                    egui::CursorIcon::ResizeHorizontal
                } else {
                    egui::CursorIcon::ResizeVertical
                });
            if response.hovered() || response.dragged() {
                let stroke = Stroke::new(1.5, palette.accent);
                if *vertical {
                    ui.painter().vline(div_rect.center().x, div_rect.y_range(), stroke);
                } else {
                    ui.painter()
                        .hline(div_rect.x_range(), div_rect.center().y, stroke);
                }
            }
            if response.dragged()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                if *vertical {
                    let ratio = ((pointer.x - bounds.left() - TEAM_GAP / 2.)
                        / (bounds.width() - TEAM_GAP).max(1.))
                        .clamp(0.22, 0.78);
                    self.team_workspace.split_x = ratio;
                } else {
                    let ratio = ((pointer.y - bounds.top() - TEAM_GAP / 2.)
                        / (bounds.height() - TEAM_GAP).max(1.))
                        .clamp(0.22, 0.78);
                    self.team_workspace.split_y = ratio;
                }
                ctx.request_repaint();
            }
        }

        // Paint every slot with its own title bar + scroll area.
        for (index, rect) in rects.iter().enumerate() {
            let tab = slots
                .get(index)
                .cloned()
                .unwrap_or(TeamTabId::Manager);
            let is_focused = focused == tab;
            self.paint_team_slot(ui, ctx, index, *rect, tab, is_focused);
        }

        // Drag a sub-tab onto a slot to swap it in.
        self.team_slot_drop(ui, ctx, &rects, bounds);
    }

    fn paint_team_slot(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        index: usize,
        rect: Rect,
        tab: TeamTabId,
        focused: bool,
    ) {
        let palette = Palette::of(ui);
        let mut pane = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        // Never let slot content (scrollbars, long bubbles, tooltips) spill over
        // the rounded border or into the neighbouring slot.
        pane.set_clip_rect(ui.clip_rect().intersect(rect));

        // Focus outline (accent for focused, thin line otherwise).
        let stroke = Stroke::new(if focused { 1.5 } else { 1. }, if focused { palette.accent } else { palette.line });
        pane.painter()
            .rect_stroke(rect.shrink(0.5), 8., stroke, StrokeKind::Inside);

        // Click anywhere in the slot focuses it (non-consuming read, so buttons
        // and text selection keep working). The `rect_contains_pointer` guard
        // keeps the focus switch from firing when an overlay — a Worktree Diff
        // dialog, the settings page, or a slot title-bar dropdown — is covering
        // the slot: it is false whenever another egui layer/area sits on top of
        // the pointer, so clicks inside popups can never leak through.
        let clicked = ui.rect_contains_pointer(rect)
            && ctx.input(|input| input.pointer.any_pressed());
        if clicked && !focused {
            self.team_workspace.focus(tab.clone());
            if let TeamTabId::Member(id) = &tab
                && let Some(member) = self.team_workspace.members.get(id)
            {
                self.load_models(ctx, member.provider, false);
            }
            ctx.request_repaint();
        }

        let title_h = 30.;
        let title_rect =
            Rect::from_min_max(rect.min, egui::pos2(rect.max.x, (rect.min.y + title_h).min(rect.max.y)));
        self.paint_slot_title_bar(&mut pane, ctx, index, title_rect, &tab, focused);

        // Keep a small safe margin at the bottom so scrolled content never draws
        // over the rounded bottom corners of the slot.
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.min.x + 8., title_rect.max.y),
            egui::pos2(rect.max.x - 8., rect.max.y - 4.),
        );
        let mut content_ui = pane.new_child(
            egui::UiBuilder::new()
                .id(("team slot content", index, self.epoch))
                .max_rect(content_rect),
        );
        content_ui.set_clip_rect(pane.clip_rect().intersect(content_rect));
        // The scroll id must follow the *tab*, not the slot index: swapping slots
        // must not carry one conversation's scroll offset into another's.
        let is_chat = matches!(tab, TeamTabId::Manager | TeamTabId::Member(_));
        // 任务轮次定位的那一帧不能跟随底部，否则高亮目标会被立即拉回最新消息。
        let locating_task = match &tab {
            TeamTabId::Member(id) => self
                .team_workspace
                .members
                .get(id)
                .is_some_and(|member| member.pending_scroll_task.is_some()),
            _ => false,
        };
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("team slot", &tab))
            .scroll_source(SCROLL_SOURCE)
            .auto_shrink([false, false]);
        if is_chat && !locating_task {
            scroll = scroll.stick_to_bottom(true);
        }
        scroll.show(&mut content_ui, |ui| {
            ui.add_space(4.);
            self.paint_team_slot_body(ui, ctx, tab.clone());
            // Consume the one-shot reveal flags at the very end of the chat so
            // egui scrolls to the freshly written cursor, not the previous turn.
            let reveal = match &tab {
                TeamTabId::Manager => std::mem::take(&mut self.view.reveal_outgoing),
                TeamTabId::Member(id) => self
                    .team_workspace
                    .members
                    .get_mut(id)
                    .is_some_and(|member| std::mem::take(&mut member.reveal_bottom)),
                TeamTabId::OrgChart => false,
            };
            if reveal {
                ui.scroll_to_cursor(Some(Align::Max));
            }
            ui.add_space(12.);
        });
    }

    fn paint_slot_title_bar(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        index: usize,
        rect: Rect,
        tab: &TeamTabId,
        focused: bool,
    ) {
        let palette = Palette::of(ui);
        let (name, provider, kind, label, model_label, rework, branch) = match tab {
            TeamTabId::OrgChart => {
                let (kind, label) = match org_tab_status(self.team_org_chart().as_ref()) {
                    OrgTabStatus::Waiting => (MemberStatusKind::Waiting, "待处理"),
                    OrgTabStatus::Completed => (MemberStatusKind::Completed, "已完成"),
                    OrgTabStatus::Working(_) => (MemberStatusKind::Working, "执行中"),
                    OrgTabStatus::Coordinating => (MemberStatusKind::Idle, "协调中"),
                    OrgTabStatus::Planning => (MemberStatusKind::Idle, "规划中"),
                };
                (
                    "团队架构".to_owned(),
                    None,
                    kind,
                    label,
                    String::new(),
                    0u32,
                    None,
                )
            }
            TeamTabId::Manager => {
                let working = self.view.run.is_some()
                    || self
                        .team_workspace
                        .members
                        .values()
                        .any(MemberPaneState::is_live);
                let (kind, label) = if working {
                    (MemberStatusKind::Working, MemberStatusKind::Working.label())
                } else {
                    (MemberStatusKind::Idle, MemberStatusKind::Idle.label())
                };
                let name = self.team_manager_name().unwrap_or_else(|| "Master".to_owned());
                (
                    name,
                    Some(self.view.provider),
                    kind,
                    label,
                    self.view.provider.label().to_owned(),
                    0u32,
                    None,
                )
            }
            TeamTabId::Member(id) => match self.team_workspace.members.get(id).cloned() {
                Some(member) => {
                    let (kind, label) = member_status(&member);
                    let model_label = self.member_model_label(&member);
                    (
                        member.member_name,
                        Some(member.provider),
                        kind,
                        label,
                        model_label,
                        member.rework_count,
                        member.worktree_branch.clone(),
                    )
                }
                None => (
                    "成员".to_owned(),
                    None,
                    MemberStatusKind::Idle,
                    "空闲",
                    String::new(),
                    0,
                    None,
                ),
            },
        };

        ui.painter().rect_filled(
            rect,
            0.,
            if focused { palette.tint } else { palette.soft },
        );

        let tab_labels: Vec<(TeamTabId, String)> = self
            .team_workspace
            .tabs
            .iter()
            .map(|t| (t.clone(), self.team_tab_display_label(t)))
            .collect();

        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(8., 0.)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 6.;

        if let Some(provider) = provider {
            // A real layout item keeps the logo vertically centred with the
            // title in `Align::Center` and prevents its top half being clipped.
            let (logo_rect, _) = bar.allocate_exact_size(vec2(14., 14.), egui::Sense::hover());
            paint_provider_logo(&bar, provider, logo_rect);
        }
        bar.label(RichText::new(&name).strong().size(12.5).color(palette.ink));
        let dot_color = status_color(kind, palette);
        let (dot, _) = bar.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
        bar.painter().circle_filled(dot.center(), 3.5, dot_color);
        bar.label(RichText::new(label).size(11.).color(dot_color));
        if !model_label.is_empty() {
            bar.label(RichText::new(model_label).size(10.5).color(palette.muted));
        }
        if rework > 0 {
            bar.label(
                RichText::new(format!("返工 {rework} 次"))
                    .size(10.5)
                    .color(palette.warn),
            );
        }
        if let Some(branch) = branch.as_deref().filter(|branch| !branch.is_empty()) {
            bar.label(
                RichText::new(branch)
                    .monospace()
                    .size(10.5)
                    .color(palette.muted),
            )
            .on_hover_text(branch);
        }

        bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            if ui
                .add(
                    Button::new(
                        RichText::new("单屏")
                            .size(11.)
                            .color(if focused { palette.accent } else { palette.muted }),
                    )
                    .frame(false),
                )
                .on_hover_text("仅显示当前格位（切回单屏）")
                .clicked()
            {
                self.team_workspace.focus(tab.clone());
                self.team_workspace.set_layout(TeamLayoutMode::Single);
                ctx.request_repaint();
            }
            let selected_label = tab_labels
                .iter()
                .find(|(t, _)| t == tab)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| name.clone());
            egui::ComboBox::from_id_salt(("team slot swap", index))
                .width(110.)
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    for (t, label) in &tab_labels {
                        if ui.selectable_label(t == tab, label).clicked() {
                            self.team_workspace.assign_slot(index, t.clone());
                            ctx.request_repaint();
                        }
                    }
                });
        });
    }

    fn paint_team_slot_body(&mut self, ui: &mut Ui, ctx: &egui::Context, tab: TeamTabId) {
        match tab {
            TeamTabId::Manager => self.conversation(ui),
            TeamTabId::OrgChart => self.paint_org_chart_tab(ui, ctx),
            TeamTabId::Member(dispatch_id) => {
                let Some(member) = self.team_workspace.members.get(&dispatch_id).cloned() else {
                    let palette = Palette::of(ui);
                    ui.label(
                        RichText::new(Language::in_ui(ui).text("该成员已清空"))
                            .color(palette.muted)
                            .size(13.),
                    );
                    return;
                };
                if let Some(error) = member.error.as_deref().filter(|error| !error.is_empty()) {
                    ui.label(RichText::new(error).size(11.).color(Palette::of(ui).danger));
                }
                self.paint_member_actions(ui, ctx, &dispatch_id);
                self.paint_member_stream(ui, &member);
                // Keep the chat chronological: newest message first, then the
                // approval / question that arrived after it.
                self.paint_member_approval_question(ui, ctx, &dispatch_id);
            }
        }
    }

    fn paint_member_stream(&mut self, ui: &mut Ui, member: &MemberPaneState) {
        let transcript = &member.transcript;
        let snapshot = member.snapshot.as_ref();
        let agents = member_agents(transcript, snapshot);
        let mut task_scroll = TaskScrollContext {
            pending: member.pending_scroll_task.clone(),
            highlight: member.highlighted_message,
        };
        let selected = self.render_conversation_stream(ui, member, &agents, &mut task_scroll);
        // 渲染期间消费掉一次性定位请求，并把新的高亮截止时间写回成员状态。
        if let Some(state) = self.team_workspace.members.get_mut(&member.dispatch_id) {
            state.pending_scroll_task = task_scroll.pending;
            state.highlighted_message = task_scroll.highlight;
        }
        let _ = selected;

        // Fallback: history may not be loaded yet (fresh dispatch or app restore).
        // Show the dispatch's accumulated output so the pane is never blank.
        if transcript.messages.is_empty() && snapshot.is_none() && !member.output.trim().is_empty() {
            ui.add_space(6.);
            let work = Work::default();
            let links = ReplyFileLinks::new(&member.cwd, self.remote.as_ref(), &work);
            render_document(ui, &mut self.markdown, &mut self.files, &member.output, links);
        }
    }

    /// Render any pending approval / question inside the member pane. Orchestration
    /// worker approvals go through `collaborations.action`; user-steered direct runs
    /// go through `run_command` on the direct run id.
    fn paint_member_approval_question(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        dispatch_id: &str,
    ) {
        let Some(member) = self.team_workspace.members.get(dispatch_id).cloned() else {
            return;
        };
        let live = member.live_snapshot();
        let approval = live.and_then(|snapshot| snapshot.approval.as_ref());
        let question = live.and_then(|snapshot| snapshot.question.as_ref());

        if let Some(run_id) = member.direct_run_id.as_deref() {
            if let Some(approval) = approval {
                self.paint_member_direct_approval(ui, ctx, run_id, approval);
            }
            if let Some(question) = question {
                self.paint_member_direct_question(ui, ctx, run_id, question);
            }
        } else {
            if let Some(approval) = member.approval.as_ref().or(approval) {
                self.paint_member_orch_approval(ui, ctx, dispatch_id, &member.title, approval);
            }
            if let Some(question) = member.question.as_ref().or(question) {
                self.paint_member_orch_question(ui, ctx, dispatch_id, &member.title, question);
            }
        }
    }

    fn paint_member_direct_approval(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        run_id: &str,
        approval: &Approval,
    ) {
        if let Some(command) = render_approval(ui, approval, self.run_command_pending) {
            self.run_command(ctx, run_id.to_owned(), command);
        }
    }

    fn paint_member_direct_question(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        run_id: &str,
        question: &QuestionRequest,
    ) {
        let key_prefix = format!("team:direct:{run_id}");
        if let Some(answers) = self.paint_member_question_card(ui, "等待你回答", &key_prefix, question)
        {
            self.run_command(
                ctx,
                run_id.to_owned(),
                RunCommand::Answer {
                    question_id: question.id.clone(),
                    answers,
                },
            );
        }
    }

    fn paint_member_orch_approval(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        dispatch_id: &str,
        member_title: &str,
        approval: &Approval,
    ) {
        let palette = Palette::of(ui);
        surface(palette, palette.tint, Margin::symmetric(12, 9))
            .corner_radius(11)
            .stroke(Stroke::new(1., palette.accent))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(dot.center(), 4., Color32::from_rgb(217, 119, 6));
                    ui.label(
                        RichText::new(format!("{member_title} · 需要审批：{}", approval.title))
                            .strong()
                            .size(12.5)
                            .color(palette.ink),
                    );
                });
                if !approval.details.is_empty() {
                    ui.add_space(4.);
                    ui.add(
                        Label::new(
                            RichText::new(&approval.details)
                                .monospace()
                                .size(11.5)
                                .color(palette.muted),
                        )
                        .wrap()
                        .selectable(true),
                    );
                }
                ui.add_space(6.);
                let busy = self
                    .collaborations
                    .writing
                    .contains(&format!("approve:{dispatch_id}"));
                ui.horizontal_wrapped(|ui| {
                    if approval.options.is_empty() {
                        if ui
                            .add_enabled(
                                !busy,
                                Button::new(
                                    RichText::new("允许").color(palette.on_accent),
                                )
                                .fill(palette.accent)
                                .corner_radius(7.),
                            )
                            .clicked()
                        {
                            self.collaborations.action(
                                ctx,
                                format!("approve:{dispatch_id}"),
                                serde_json::json!({
                                    "action": "approve",
                                    "dispatch_id": dispatch_id,
                                    "approval_id": approval.id,
                                    "allow": true
                                }),
                            );
                        }
                        if ui
                            .add_enabled(!busy, Button::new("拒绝").corner_radius(7.))
                            .clicked()
                        {
                            self.collaborations.action(
                                ctx,
                                format!("approve:{dispatch_id}"),
                                serde_json::json!({
                                    "action": "approve",
                                    "dispatch_id": dispatch_id,
                                    "approval_id": approval.id,
                                    "allow": false
                                }),
                            );
                        }
                    } else {
                        for option in &approval.options {
                            let reject = matches!(
                                option.kind.as_str(),
                                "reject_once" | "reject_always"
                            );
                            let button = if reject {
                                Button::new(&option.label).corner_radius(7.)
                            } else {
                                Button::new(
                                    RichText::new(&option.label).color(palette.on_accent),
                                )
                                .fill(palette.accent)
                                .corner_radius(7.)
                            };
                            if ui.add_enabled(!busy, button).clicked() {
                                self.collaborations.action(
                                    ctx,
                                    format!("approve:{dispatch_id}"),
                                    serde_json::json!({
                                        "action": "approve",
                                        "dispatch_id": dispatch_id,
                                        "approval_id": approval.id,
                                        "option_id": option.id
                                    }),
                                );
                            }
                        }
                    }
                });
            });
        ui.add_space(6.);
    }

    fn paint_member_orch_question(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        dispatch_id: &str,
        member_title: &str,
        question: &QuestionRequest,
    ) {
        let key_prefix = format!("team:{dispatch_id}");
        if let Some(answers) =
            self.paint_member_question_card(ui, &format!("{member_title} · 等待你回答"), &key_prefix, question)
        {
            self.collaborations.action(
                ctx,
                format!("answer:{dispatch_id}"),
                serde_json::json!({
                    "action": "answer_question",
                    "dispatch_id": dispatch_id,
                    "question_id": question.id,
                    "answers": answers
                }),
            );
        }
        ui.add_space(6.);
    }

    /// Render the question card, returning the collected answers when submitted.
    fn paint_member_question_card(
        &mut self,
        ui: &mut Ui,
        title: &str,
        key_prefix: &str,
        question: &QuestionRequest,
    ) -> Option<QuestionAnswers> {
        let palette = Palette::of(ui);
        let mut submitted = None;
        surface(palette, palette.tint, Margin::symmetric(12, 9))
            .corner_radius(11)
            .stroke(Stroke::new(1., palette.accent))
            .show(ui, |ui| {
                ui.strong(title);
                let mut answers = QuestionAnswers::new();
                let mut valid = !question.questions.is_empty();
                for item in &question.questions {
                    let key = format!("{key_prefix}:{}:{}", question.id, item.id);
                    let mut draft = self
                        .view
                        .helper_forms
                        .questions
                        .remove(&key)
                        .unwrap_or_else(|| QuestionDraft {
                            use_custom: item.options.is_empty() && item.allow_custom,
                            ..Default::default()
                        });
                    ui.push_id((&question.id, &item.id), |ui| draft.show(ui, item));
                    let values = draft.answers(item);
                    valid &= item.accepts(&values);
                    answers.insert(item.id.clone(), values);
                    self.view.helper_forms.questions.insert(key, draft);
                }
                if ui
                    .add_enabled(
                        valid,
                        Button::new(RichText::new("提交回答").color(palette.on_accent))
                            .fill(palette.accent)
                            .corner_radius(7.),
                    )
                    .clicked()
                {
                    submitted = Some(answers);
                }
            });
        submitted
    }

    fn member_model_label(&self, member: &MemberPaneState) -> String {
        match member.selection.model.as_deref() {
            Some(id) => self
                .models
                .get(&member.provider)
                .and_then(|catalog| catalog.models.iter().find(|model| model.id == id))
                .map(|model| model.label.trim())
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| id.to_owned()),
            None => member.provider.label().to_owned(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_member_info_bar(
        &mut self,
        ui: &mut Ui,
        name: &str,
        title: &str,
        provider: Provider,
        model_label: &str,
        status_kind: MemberStatusKind,
        status_label: &str,
        branch: Option<&str>,
        rework: u32,
        error: Option<&str>,
    ) -> bool {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let mut back = false;
        surface(palette, palette.soft, Margin::symmetric(11, 7))
            .corner_radius(10)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.;
                    member_heading(ui, name, palette);
                    ui.add(AtomLayout::new((
                        provider_logo(ui, provider),
                        RichText::new(model_label).size(11.5).color(palette.muted),
                    )));
                    let dot_color = status_color(status_kind, palette);
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.5, dot_color);
                        ui.label(RichText::new(language.text(status_label)).size(11.5).color(dot_color));
                    });
                    if let Some(branch) = branch.filter(|branch| !branch.is_empty()) {
                        ui.label(
                            RichText::new(branch).monospace().size(11.).color(palette.muted),
                        )
                        .on_hover_text(branch);
                    }
                    if rework > 0 {
                        ui.label(
                            RichText::new(language.format(
                                "返工 {count} 次",
                                &[("count", &rework.to_string())],
                            ))
                            .size(11.)
                            .color(palette.warn),
                        );
                    }
                    if !title.is_empty() {
                        ui.label(RichText::new(title).size(11.).color(palette.muted));
                    }
                    if let Some(error) = error {
                        ui.label(RichText::new(error).size(11.).color(palette.danger));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(language.text("返回 Master")).clicked() {
                            back = true;
                        }
                    });
                });
            });
        ui.add_space(4.);
        back
    }

    /// Lightweight member action row: Worktree Diff/merge/cleanup and the in-pane
    /// "打回重做" feedback input. Shared between single and grid mode.
    fn paint_member_actions(&mut self, ui: &mut Ui, ctx: &egui::Context, dispatch_id: &str) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let Some(member) = self.team_workspace.members.get(dispatch_id).cloned() else {
            return;
        };
        let branch = member.worktree_branch.clone();
        let status = member.status.clone();
        let reject_open = member.reject_open;
        let cleanup_confirm = member.cleanup_confirm;

        let has_worktree = branch.as_deref().is_some_and(|branch| !branch.is_empty());
        let non_running = matches!(status.as_str(), "completed" | "failed" | "stopped");
        if !has_worktree && !non_running {
            return;
        }

        let mut do_diff = false;
        let mut do_merge = false;
        let mut do_cleanup = false;
        let mut toggle_reject = false;
        let mut toggle_cleanup = false;
        let mut do_reject = false;

        surface(palette, palette.soft, Margin::symmetric(11, 6))
            .corner_radius(8)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    if has_worktree {
                        if ui
                            .add(
                                Button::new(
                                    RichText::new("查看 Diff").size(11.5).color(palette.ink),
                                )
                                .corner_radius(7.),
                            )
                            .clicked()
                        {
                            do_diff = true;
                        }
                        if ui
                            .add(
                                Button::new(
                                    RichText::new("合并分支").size(11.5).color(palette.accent),
                                )
                                .corner_radius(7.),
                            )
                            .clicked()
                        {
                            do_merge = true;
                        }
                        if cleanup_confirm {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("确认清理").size(11.5).color(palette.danger),
                                    )
                                    .corner_radius(7.),
                                )
                                .clicked()
                            {
                                do_cleanup = true;
                            }
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("取消").size(11.5).color(palette.muted),
                                    )
                                    .corner_radius(7.),
                                )
                                .clicked()
                            {
                                toggle_cleanup = true;
                            }
                        } else if ui
                            .add(
                                Button::new(
                                    RichText::new("清理 Worktree")
                                        .size(11.5)
                                        .color(palette.muted),
                                )
                                .corner_radius(7.),
                            )
                            .clicked()
                        {
                            toggle_cleanup = true;
                        }
                    }
                    if non_running && ui
                        .add(
                            Button::new(
                                RichText::new("打回重做").size(11.5).color(palette.warn),
                            )
                            .corner_radius(7.),
                        )
                        .clicked()
                    {
                        toggle_reject = true;
                    }
                });
                if reject_open {
                    ui.add_space(4.);
                    let mut feedback = member.reject_feedback.clone();
                    input::text_edit(
                        ui,
                        TextEdit::singleline(&mut feedback)
                            .desired_width(f32::INFINITY)
                            .hint_text(input::hint_text(language.text(
                                "填写打回意见，提交后成员在原文上下文继续修改…",
                            ))),
                        false,
                    );
                    if let Some(m) = self.team_workspace.members.get_mut(dispatch_id) {
                        m.reject_feedback = feedback.clone();
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !feedback.trim().is_empty(),
                                Button::new(RichText::new("提交打回").color(palette.on_accent))
                                    .fill(palette.warn)
                                    .corner_radius(7.),
                            )
                            .clicked()
                        {
                            do_reject = true;
                        }
                    });
                }
            });
        ui.add_space(4.);

        if do_diff {
            self.collaborations.load_diff(
                ctx,
                dispatch_id.to_owned(),
                member.title.clone(),
            );
        }
        if do_merge {
            self.collaborations.action(
                ctx,
                format!("merge:{dispatch_id}"),
                serde_json::json!({"action": "merge_worktree", "dispatch_id": dispatch_id}),
            );
        }
        if do_cleanup {
            self.collaborations.action(
                ctx,
                format!("cleanup:{dispatch_id}"),
                serde_json::json!({
                    "action": "cleanup_worktree",
                    "dispatch_id": dispatch_id,
                    "delete_branch": true
                }),
            );
        }
        if let Some(m) = self.team_workspace.members.get_mut(dispatch_id) {
            if toggle_reject {
                m.reject_open = !m.reject_open;
                if !m.reject_open {
                    m.reject_feedback.clear();
                }
            }
            if toggle_cleanup {
                m.cleanup_confirm = !m.cleanup_confirm;
            }
            if do_reject {
                let feedback = if m.reject_feedback.trim().is_empty() {
                    "用户未填写具体修改意见，请重新与用户确认需求。".to_owned()
                } else {
                    m.reject_feedback.trim().to_owned()
                };
                m.reject_open = false;
                m.reject_feedback.clear();
                self.collaborations.action(
                    ctx,
                    format!("reject:{dispatch_id}"),
                    serde_json::json!({
                        "action": "reject_member",
                        "dispatch_id": dispatch_id,
                        "message": feedback
                    }),
                );
            }
        }
    }

    /// Highlight a slot under the dragged sub-tab and swap it in on release.
    fn team_slot_drop(
        &mut self,
        ui: &Ui,
        ctx: &egui::Context,
        rects: &[Rect],
        bounds: Rect,
    ) {
        let Some(payload) = egui::DragAndDrop::payload::<(u64, TeamTabId)>(ctx) else {
            return;
        };
        if payload.0 != self.epoch {
            return;
        }
        let Some(pointer) = ctx
            .pointer_latest_pos()
            .filter(|point| bounds.contains(*point))
        else {
            return;
        };
        let Some(index) = rects.iter().position(|rect| rect.contains(pointer)) else {
            return;
        };
        let target = rects[index];
        let accent = Palette::of(ui).accent;
        ui.painter().rect(
            target.shrink(2.),
            6.,
            accent.gamma_multiply(0.13),
            Stroke::new(1.5, accent),
            StrokeKind::Inside,
        );
        if ctx.input(|input| input.pointer.any_released()) {
            egui::DragAndDrop::take_payload::<(u64, TeamTabId)>(ctx);
            let tab = payload.1.clone();
            // Never allow dropping a tab onto a slot already holding the same slot's
            // target in a way that duplicates — assign_slot swaps instead.
            self.team_workspace.assign_slot(index, tab);
            ctx.request_repaint();
        }
    }
}

fn team_sub_tab(
    ui: &mut Ui,
    provider: Option<Provider>,
    name: &str,
    kind: MemberStatusKind,
    status_label: &str,
    selected: bool,
) -> egui::Response {
    let palette = Palette::of(ui);
    let name = name.trim();
    let name = if name.is_empty() { "成员" } else { name };
    let label = format!("{name} · {status_label}");
    let name_color = if selected { palette.ink } else { palette.muted };
    let dot_color = status_color(kind, palette);
    let name_galley = ui.painter().layout_no_wrap(
        name.to_owned(),
        FontId::proportional(12.5),
        name_color,
    );
    let status_galley = ui.painter().layout_no_wrap(
        status_label.to_owned(),
        FontId::proportional(11.),
        dot_color,
    );
    let name_w = name_galley.size().x;
    let status_w = status_galley.size().x;
    let logo_w = if provider.is_some() { 16. } else { 0. };
    let gap = 6.;
    let dot_w = 8.;
    let width = 12. + logo_w + gap
        + name_w + gap
        + dot_w + gap
        + status_w + 12.;
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, 28.), egui::Sense::click_and_drag());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, &label)
    });
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            palette.tint
        } else if response.hovered() || response.has_focus() {
            palette.accent_soft
        } else {
            palette.soft
        };
        ui.painter().rect_filled(rect, 9., fill);
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                9.,
                Stroke::new(1., palette.tint_line),
                StrokeKind::Inside,
            );
        }
        let mut x = rect.left() + 12.;
        if let Some(provider) = provider {
            let logo_rect = Rect::from_center_size(egui::pos2(x + 7., rect.center().y), vec2(14., 14.));
            paint_provider_logo(ui, provider, logo_rect);
            x += logo_w + gap;
        }
        let name_pos = egui::pos2(x, rect.center().y - name_galley.size().y * 0.5);
        ui.painter().galley(name_pos, name_galley, name_color);
        x += name_w + gap;
        ui.painter().circle_filled(egui::pos2(x + dot_w / 2., rect.center().y), 3.5, dot_color);
        x += dot_w + gap;
        let status_pos = egui::pos2(x, rect.center().y - status_galley.size().y * 0.5);
        ui.painter().galley(status_pos, status_galley, dot_color);
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_tab_wheel_maps_vertical_and_preserves_horizontal_input() {
        assert_eq!(team_tab_scroll_target(20., 80., vec2(-2., -18.), false), (38., true));
        assert_eq!(team_tab_scroll_target(20., 80., vec2(1., 18.), false), (2., true));
        assert_eq!(team_tab_scroll_target(2., 80., vec2(0., 50.), false), (0., true));
        assert_eq!(team_tab_scroll_target(78., 80., vec2(0., -50.), false), (80., true));
        assert_eq!(team_tab_scroll_target(20., 80., vec2(-14., -6.), false), (34., false));
        assert_eq!(team_tab_scroll_target(20., 80., vec2(-8., -18.), true), (28., false));
        assert_eq!(team_tab_scroll_target(0., -5., vec2(0., -18.), false), (0., true));
    }

    #[test]
    fn team_tab_wheel_scrolls_the_viewport_only_when_hovered() {
        let ctx = egui::Context::default();
        let frame = |events| {
            let mut tabs = Rect::NOTHING;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320., 180.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(120., 28. + THIN_SCROLL_CLEARANCE),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                team_tab_scroll(ui, |ui| {
                                    tabs = ui.allocate_exact_size(vec2(350., 28.), egui::Sense::hover()).0;
                                });
                            },
                        );
                    });
                },
            );
            tabs
        };
        let wheel = || egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -6.),
            modifiers: egui::Modifiers::NONE,
        };
        let original = frame(vec![]);
        frame(vec![egui::Event::PointerMoved(original.min + vec2(30., 14.)), wheel()]);
        let scrolled = frame(vec![]);
        assert_eq!(scrolled.left(), original.left() - 6.);
        frame(vec![egui::Event::PointerMoved(egui::pos2(250., 120.)), wheel()]);
        assert_eq!(frame(vec![]).left(), scrolled.left());
    }
    use crate::orchestration::{LiveOrgManager, LiveOrgRole, LiveTeamOrg, WorkerDispatch};

    fn org_for_tab_status(stage: &str, roles: &[(&str, bool)]) -> LiveTeamOrg {
        LiveTeamOrg {
            team_id: Some("team".into()),
            team_name: "研发团队".into(),
            stage: stage.into(),
            manager: LiveOrgManager {
                name: "Master".into(),
                provider: Provider::Codex,
                model: None,
                status: "coordinating".into(),
                status_label: "协调推进中".into(),
            },
            roles: roles
                .iter()
                .enumerate()
                .map(|(index, (status, needs_attention))| LiveOrgRole {
                    member_id: format!("m{index}"),
                    name: format!("角色{index}"),
                    provider: Provider::Codex,
                    model: None,
                    reasoning_effort: None,
                    dispatch_id: None,
                    conversation_id: None,
                    status: (*status).into(),
                    rework_count: 0,
                    worktree_branch: None,
                    needs_attention: *needs_attention,
                    tasks: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn org_tab_status_counts_only_truly_executing_roles() {
        // No snapshot at all → still planning.
        assert_eq!(org_tab_status(None), OrgTabStatus::Planning);

        // Attention wins over every other state.
        let org = org_for_tab_status("running", &[("working", true)]);
        assert_eq!(org_tab_status(Some(&org)), OrgTabStatus::Waiting);

        // A finished run wins over the executing count.
        let org = org_for_tab_status("completed", &[("working", false)]);
        assert_eq!(org_tab_status(Some(&org)), OrgTabStatus::Completed);

        // Only `working` / `reworking` roles count as active.
        let org = org_for_tab_status(
            "running",
            &[("working", false), ("waiting_deps", false), ("reworking", false)],
        );
        assert_eq!(org_tab_status(Some(&org)), OrgTabStatus::Working(2));

        // Roles exist but nobody executes (wave gap / Master summarising) →
        // 协调中, never a bogus busy count over every role.
        let org = org_for_tab_status("running", &[("waiting_deps", false), ("idle", false)]);
        assert_eq!(org_tab_status(Some(&org)), OrgTabStatus::Coordinating);

        // No roles planned yet → 规划中.
        let org = org_for_tab_status("planning", &[]);
        assert_eq!(org_tab_status(Some(&org)), OrgTabStatus::Planning);
    }

    fn dispatch(status: &str, rework: u32) -> WorkerDispatch {
        WorkerDispatch {
            id: "d1".into(),
            run_id: "run-1".into(),
            task_id: "task-1".into(),
            title: String::new(),
            spec: String::new(),
            provider: Provider::Codex,
            model: None,
            reasoning_effort: None,
            permission_mode: None,
            worktree_mode: "current".into(),
            worktree_path: None,
            worktree_branch: None,
            base_commit: None,
            worker_session_id: None,
            worker_run_id: None,
            status: status.into(),
            outcome: None,
            summary: String::new(),
            files_modified: Vec::new(),
            output: String::new(),
            error: None,
            reported_model: None,
            progress_note: None,
            progress_updated_at: None,
            approval: None,
            question: None,
            retry_of_dispatch_id: None,
            failure_count: 0,
            depth: 0,
            keep_open: false,
            cleared: false,
            origin_client_id: None,
            created_at: 0,
            updated_at: 0,
            ended_at: None,
            member_id: Some("frontend".into()),
            member_name: Some("前端开发".into()),
            wave_id: None,
            rework_count: rework,
            last_activity_at: None,
        }
    }

    #[test]
    fn member_heading_reserves_space_between_icon_and_role_name() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut icon_rect = Rect::NOTHING;
        let frame = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let palette = Palette::of(ui);
                    icon_rect = member_heading(ui, "后端", palette)
                        .rect(egui::Id::new(Icon::Agent))
                        .unwrap();
                });
            });
        });
        let role = frame.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == "后端" => Some(text),
            _ => None,
        });
        assert!(role.unwrap().pos.x >= icon_rect.right() + 6.);
    }

    #[test]
    fn member_status_classification_distinguishes_all_states() {
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("running", 0), "/work")).0, MemberStatusKind::Working);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("starting", 0), "/work")).0, MemberStatusKind::Working);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("running", 2), "/work")).0, MemberStatusKind::Reworking);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("waiting_approval", 0), "/work")).0, MemberStatusKind::Waiting);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("waiting_answer", 0), "/work")).0, MemberStatusKind::Waiting);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("failed", 0), "/work")).0, MemberStatusKind::Failed);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("circuit_broken", 0), "/work")).0, MemberStatusKind::Failed);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("completed", 0), "/work")).0, MemberStatusKind::Completed);
        assert_eq!(member_status(&MemberPaneState::from_dispatch(&dispatch("", 0), "/work")).0, MemberStatusKind::Idle);
    }

    #[test]
    fn org_status_kind_maps_live_org_statuses_to_the_right_colours() {
        assert_eq!(org_status_kind("working", false), MemberStatusKind::Working);
        assert_eq!(org_status_kind("reworking", false), MemberStatusKind::Reworking);
        assert_eq!(org_status_kind("completed", false), MemberStatusKind::Completed);
        assert_eq!(org_status_kind("waiting_deps", false), MemberStatusKind::Idle);
        assert_eq!(org_status_kind("ready", false), MemberStatusKind::Idle);
        assert_eq!(org_status_kind("waiting_approval", false), MemberStatusKind::Waiting);
        assert_eq!(org_status_kind("waiting_user", false), MemberStatusKind::Waiting);
        assert_eq!(org_status_kind("idle", false), MemberStatusKind::Idle);

        // Failed is red even when the role also needs attention.
        assert_eq!(org_status_kind("failed", true), MemberStatusKind::Failed);
        assert_eq!(org_status_kind("failed", false), MemberStatusKind::Failed);
        // Any other attention state gets the amber reminder.
        assert_eq!(org_status_kind("working", true), MemberStatusKind::Waiting);
        assert_eq!(org_status_kind("waiting_deps", true), MemberStatusKind::Waiting);
        assert_eq!(org_status_kind("idle", true), MemberStatusKind::Waiting);
    }

    #[test]
    fn layout_switcher_renders_pane_order_and_theme_contrast() {
        for (theme, palette) in [
            (egui::Theme::Light, Palette::LIGHT),
            (egui::Theme::Dark, Palette::DARK),
        ] {
            let ctx = egui::Context::default();
            ctx.set_theme(theme);
            let frame = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    team_layout_switcher(ui, TeamLayoutMode::GridThree);
                });
            });
            let mut windows: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(window) if window.rect.size() == vec2(14., 12.) => Some(window),
                    _ => None,
                })
                .collect();
            windows.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
            assert_eq!(windows.len(), 5);
            for (index, window) in windows.into_iter().enumerate() {
                let (fill, color) = if index == 3 {
                    (palette.accent, palette.on_accent)
                } else {
                    (palette.canvas, palette.muted)
                };
                let bounds = window.rect;
                assert_eq!(window.stroke, Stroke::new(1.25, color));
                assert!(frame.shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::Rect(button)
                        if button.rect == Rect::from_center_size(bounds.center(), TEAM_LAYOUT_BUTTON_SIZE)
                            && button.fill == fill
                )));
                let dividers: Vec<_> = frame
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::LineSegment { points, stroke }
                            if points.iter().all(|&point| bounds.contains(point)) =>
                        {
                            assert_eq!(*stroke, window.stroke);
                            Some(*points)
                        }
                        _ => None,
                    })
                    .collect();
                let vertical = [bounds.center_top(), bounds.center_bottom()];
                let horizontal = [bounds.left_center(), bounds.right_center()];
                let right_half = [bounds.center(), bounds.right_center()];
                let expected: &[_] = match index {
                    0 => &[],
                    1 => &[vertical],
                    2 => &[horizontal],
                    3 => &[vertical, right_half],
                    _ => &[vertical, horizontal],
                };
                assert_eq!(dividers, expected);
            }
        }
    }

    #[test]
    fn grid_geometry_slot_counts_match_layout() {
        let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200., 800.));
        for (layout, expected) in [
            (TeamLayoutMode::Single, 1),
            (TeamLayoutMode::SplitHorizontal, 2),
            (TeamLayoutMode::SplitVertical, 2),
            (TeamLayoutMode::GridThree, 3),
            (TeamLayoutMode::GridFour, 4),
        ] {
            let (rects, _) = team_grid_geometry(bounds, layout, 0.5, 0.5);
            assert_eq!(rects.len(), expected, "{layout:?}");
            // Every rect stays inside bounds and is non-empty.
            for rect in &rects {
                assert!(rect.width() > 0. && rect.height() > 0., "{layout:?} empty slot");
                assert!(bounds.contains_rect(*rect), "{layout:?} slot outside bounds");
            }
        }
    }
}
