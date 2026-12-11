//! Real-time team organisation chart for the `团队架构` sub-tab.
//!
//! Visual language is inherited from `teams.rs::render_org_chart`: a centred
//! Master node, an orthogonal trunk/rail, and a single horizontally-scrollable
//! row of peer cards. Unlike the team editor preview, these cards are live:
//! they show task previews, dependency hints and attention states.

use super::effort_wave::motion_allowed;
use super::team_workspace::{org_status_kind, status_color};
use super::teams::{ORG_GAP_X, ORG_TRUNK, org_node_frame, status_pill};
use super::*;
use crate::desktop::team_workspace::ORG_RETURN_PULSE_SECS;
use crate::orchestration::{LiveOrgRole, LiveOrgTask, LiveTeamOrg};
use std::collections::{HashMap, HashSet};

/// Dedicated Master-node metrics for the live chart. The settings-page preview
/// uses a shorter `ORG_MANAGER_H`; the live node carries four dense rows and
/// needs the extra height to keep every line inside the frame at high DPI.
pub(super) const LIVE_MANAGER_W: f32 = 256.;
pub(super) const LIVE_MANAGER_H: f32 = 124.;
const LIVE_ROLE_MIN_W: f32 = 220.;
const LIVE_ROLE_MAX_W: f32 = 248.;
const TASK_PREVIEW_LIMIT: usize = 3;

/// One full downward trip takes this long; the upward report completes two
/// trips inside its `ORG_RETURN_PULSE_SECS` window.
const DOWN_PULSE_CYCLE_SECS: f64 = 1.4;
const ORG_RETURN_PULSE_LOOPS: f64 = 2.0;

fn org_return_pulse_phase(now: f64, deadline: f64) -> Option<f32> {
    if now >= deadline {
        return None;
    }
    let progress = 1. - (deadline - now).clamp(0., ORG_RETURN_PULSE_SECS) / ORG_RETURN_PULSE_SECS;
    Some(1. - (progress * ORG_RETURN_PULSE_LOOPS).fract() as f32)
}

/// A point on the orthogonal Master ↔ role connection path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OrgPulsePoint {
    pub x: f32,
    pub y: f32,
}

/// `Master bottom → (master_cx, rail_y) → (role_cx, rail_y) → Role top`, with
/// the three segment lengths. Geometry is shared by the trunk painter (outside
/// the horizontal scroll area) and the rail/branch painter (inside it), so a
/// pulse stays continuous where the two painters meet.
pub(super) fn org_pulse_path(
    master_cx: f32,
    master_bottom: f32,
    rail_y: f32,
    role_cx: f32,
    role_top: f32,
) -> ([OrgPulsePoint; 4], [f32; 3]) {
    let points = [
        OrgPulsePoint {
            x: master_cx,
            y: master_bottom,
        },
        OrgPulsePoint {
            x: master_cx,
            y: rail_y,
        },
        OrgPulsePoint {
            x: role_cx,
            y: rail_y,
        },
        OrgPulsePoint {
            x: role_cx,
            y: role_top,
        },
    ];
    let lengths = [
        (points[1].y - points[0].y).abs(),
        (points[2].x - points[1].x).abs(),
        (points[3].y - points[2].y).abs(),
    ];
    (points, lengths)
}

/// Sample the path by *global* path length. Returns the point and the segment
/// index (0 = trunk, 1 = rail, 2 = role branch) it lies on.
pub(super) fn org_pulse_sample(
    path: &([OrgPulsePoint; 4], [f32; 3]),
    t: f32,
) -> (OrgPulsePoint, usize) {
    let (points, lengths) = path;
    let total: f32 = lengths.iter().sum();
    if total <= 0. {
        return (points[0], 0);
    }
    let mut distance = t.clamp(0., 1.) * total;
    for (index, length) in lengths.iter().enumerate() {
        if distance <= *length || index == lengths.len() - 1 {
            let fraction = if *length <= 0. {
                0.
            } else {
                (distance / *length).clamp(0., 1.)
            };
            return (
                OrgPulsePoint {
                    x: points[index].x + (points[index + 1].x - points[index].x) * fraction,
                    y: points[index].y + (points[index + 1].y - points[index].y) * fraction,
                },
                index,
            );
        }
        distance -= *length;
    }
    (points[3], lengths.len() - 1)
}

/// Draw a soft glow around a solid core, independent of which painter owns the
/// segment, so the dot looks identical on trunk and rail.
fn paint_pulse_dot(painter: &egui::Painter, point: OrgPulsePoint, color: Color32) {
    let center = egui::pos2(point.x, point.y);
    painter.circle_filled(center, 7., color.gamma_multiply(0.18));
    painter.circle_filled(center, 4.2, color.gamma_multiply(0.42));
    painter.circle_filled(center, 2.1, color);
}

// Style B metrics: a compact role header plus a vertical stack of independent
// task cards. Every value is consumed by both the painter and the height
// helpers below, so the shared rail row can never clip an expanded column.
const CARD_PAD_Y: f32 = 16.; // org_node_frame shrink2(vec2(10., 8.)) — 上下对称各 8px
const HEADER_ITEM_SPACING_Y: f32 = 3.; // 收紧后的 item_spacing.y（两行之间）
const HEADER_INTERACT_H: f32 = 18.; // 收紧后的 interact_size.y，主导每行实际高度
const HEADER_ROW_H: f32 = 16.; // 16x16 provider logo / status dot + label
const STATUS_ROW_H: f32 = 16.; // status text + model name
const BADGE_ROW_H: f32 = 20.; // worktree branch + rework pill
/// 两行内容 + 上下各 8px 的框内边距 + 3px 行间距。`interact_size.y = 18`
/// 会让每行至少占 18px，因此这里按 effective row height 计算而非文字字号，
/// 保证高 DPI 下状态与模型行既不贴底也不被裁切（56px）。
const ROLE_HEADER_BASE_H: f32 = CARD_PAD_Y
    + HEADER_INTERACT_H.max(HEADER_ROW_H)
    + HEADER_ITEM_SPACING_Y
    + HEADER_INTERACT_H.max(STATUS_ROW_H)
    + 1.;
/// 徽章行只需再叠加一个行间距和自身高度（3 + 20 = 23px）。
const ROLE_HEADER_BADGE_H: f32 = HEADER_ITEM_SPACING_Y + BADGE_ROW_H;

const TASK_CARD_H: f32 = 30.;
const EMPTY_CARD_H: f32 = 24.;
const TASK_CARD_GAP: f32 = 6.;
const TASK_CARD_TOP_GAP: f32 = 8.;
const TASK_CARD_INSET: f32 = 17.;
const TOGGLE_H: f32 = 22.;
const COLUMN_BOTTOM_PAD: f32 = 6.;

fn has_badges(role: &LiveOrgRole) -> bool {
    role.worktree_branch
        .as_deref()
        .is_some_and(|branch| !branch.is_empty())
        || role.rework_count > 0
}

/// Height of the top role card. Row 1 is the provider logo + role name, row 2
/// the status dot + status + model, and row 3 only exists when there are
/// branch/rework badges to show.
pub(super) fn role_header_height(role: &LiveOrgRole) -> f32 {
    ROLE_HEADER_BASE_H + if has_badges(role) { ROLE_HEADER_BADGE_H } else { 0. }
}

/// How many task cards are visible for a role in the current expand state.
fn visible_task_count(role: &LiveOrgRole, expanded: bool) -> usize {
    if expanded {
        role.tasks.len()
    } else {
        role.tasks.len().min(TASK_PREVIEW_LIMIT)
    }
}

/// Exact height of a whole role column: header + connector gap + visible task
/// cards (including the gaps between them) + optional toggle + bottom safety
/// padding. Used as the shared horizontal ScrollArea row height so expanding
/// any role never clips its cards or its "收起" button.
pub(super) fn role_column_height(role: &LiveOrgRole, expanded: bool) -> f32 {
    let mut height = role_header_height(role) + TASK_CARD_TOP_GAP;
    if role.tasks.is_empty() {
        height += EMPTY_CARD_H;
    } else {
        let visible = visible_task_count(role, expanded);
        height += visible as f32 * TASK_CARD_H
            + visible.saturating_sub(1) as f32 * TASK_CARD_GAP;
    }
    if role.tasks.len() > TASK_PREVIEW_LIMIT {
        height += TASK_CARD_GAP + TOGGLE_H;
    }
    height + COLUMN_BOTTOM_PAD
}

/// What a click on the live chart should do. The caller owns all state changes.
pub(super) enum LiveOrgChartAction {
    Manager,
    /// 点击角色主卡：直接跳到该角色子 Tab 查看最新进度。
    Role {
        dispatch_id: Option<String>,
        member_id: String,
        name: String,
    },
    /// 点击下方某张具体任务卡片：弹出「任务交付详情」。
    Task {
        dispatch_id: Option<String>,
        member_id: String,
        role_name: String,
        task: LiveOrgTask,
    },
    ToggleExpand(String),
}

fn status_text<'a>(language: Language, role: &'a LiveOrgRole) -> &'a str {
    let zh = match role.status.as_str() {
        "working" => "工作中",
        "reworking" => "返工中",
        "waiting_approval" => "待审批",
        "waiting_user" => "待回答",
        "waiting_deps" => "等待前置",
        "failed" => "异常",
        "completed" => "已完成",
        _ => "空闲",
    };
    language.text(zh)
}

pub(super) fn task_status_label(language: Language, status: &str) -> &'static str {
    let zh = match status {
        "working" => "进行中",
        "reworking" => "返工中",
        "waiting_approval" => "待审批",
        "waiting_user" => "待回答",
        "ready" => "就绪",
        "waiting_deps" => "待前置",
        "failed" => "异常",
        "completed" => "完成",
        _ => "停止",
    };
    language.text(zh)
}

/// Paint one independent, rounded task card. Returns true when it was clicked.
fn paint_task_card(
    ui: &mut Ui,
    rect: Rect,
    task: &LiveOrgTask,
    language: Language,
    palette: Palette,
    id: egui::Id,
) -> bool {
    let response = ui.interact(rect, id, egui::Sense::click());
    let hovered = response.hovered();
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            7.,
            if hovered { palette.tint } else { palette.paper },
            Stroke::new(1., if hovered { palette.accent } else { palette.line }),
            StrokeKind::Inside,
        );

        let kind = org_status_kind(&task.status, false);
        let dot = status_color(kind, palette);
        let center_y = rect.center().y;
        let mut x = rect.left() + 9.;
        ui.painter().circle_filled(egui::pos2(x, center_y), 3., dot);
        x += 6.;

        let label_galley = ui.painter().layout_no_wrap(
            task_status_label(language, &task.status).to_owned(),
            FontId::proportional(9.5),
            dot,
        );
        let label_width = label_galley.size().x;
        let label_pos = egui::pos2(x, center_y - label_galley.size().y * 0.5);
        ui.painter().galley(label_pos, label_galley, dot);
        x += label_width + 6.;

        // waiting_deps keeps a short, clipped inline dependency hint so the
        // reason for the wait stays legible without overflowing the card.
        let hint = (task.status == "waiting_deps" && !task.deps_titles.is_empty())
            .then(|| format!("{}: {}", language.text("等待"), task.deps_titles.join("、")));
        let hint_galley = hint.as_deref().map(|text| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), FontId::proportional(9.), palette.muted)
        });
        let hint_w = hint_galley
            .as_ref()
            .map(|galley| galley.size().x.min((rect.width() * 0.42).max(24.)))
            .unwrap_or(0.);
        let gap = if hint.is_some() { 6. } else { 0. };
        let title_end = (rect.right() - 9. - hint_w - gap).max(x + 1.);

        let title_galley = ui.painter().layout_no_wrap(
            task.title.clone(),
            FontId::proportional(10.5),
            palette.ink,
        );
        let title_pos = egui::pos2(x, center_y - title_galley.size().y * 0.5);
        let title_clip = egui::Rect::from_x_y_ranges(x..=title_end, rect.y_range())
            .intersect(ui.clip_rect());
        let title_color = if hovered { palette.accent } else { palette.ink };
        ui.painter()
            .with_clip_rect(title_clip)
            .galley(title_pos, title_galley, title_color);
        if let Some(galley) = hint_galley {
            let hint_x = rect.right() - 9. - hint_w;
            let hint_pos = egui::pos2(hint_x, center_y - galley.size().y * 0.5);
            let hint_clip = egui::Rect::from_x_y_ranges(hint_x..=rect.right(), rect.y_range())
                .intersect(ui.clip_rect());
            ui.painter().with_clip_rect(hint_clip).galley(hint_pos, galley, palette.muted);
        }
    }
    let mut hover = task.title.clone();
    if !task.deps_titles.is_empty() {
        hover.push_str(&format!(
            "\n{}：{}",
            language.text("等待前置"),
            task.deps_titles.join("、")
        ));
    }
    if let Some(summary) = task.result_summary.as_deref().filter(|text| !text.trim().is_empty()) {
        hover.push_str(&format!("\n{summary}"));
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover)
        .clicked()
}

fn paint_live_role(
    ui: &mut Ui,
    rect: Rect,
    role: &LiveOrgRole,
    language: Language,
    expanded: bool,
    task_pulses: Option<(f64, &HashMap<String, f64>)>,
) -> Option<LiveOrgChartAction> {
    let palette = Palette::of(ui);
    let kind = org_status_kind(&role.status, role.needs_attention);
    let color = status_color(kind, palette);

    // Style B: the frame holds only role information. The pulse still lands
    // on this card's top midpoint; the task cards live entirely below it.
    let header_rect = Rect::from_min_size(rect.min, vec2(rect.width(), role_header_height(role)));
    let header_response = ui.interact(
        header_rect,
        ui.make_persistent_id(("live org role", &role.member_id)),
        egui::Sense::click(),
    );
    let attention = role.needs_attention || role.status == "failed";
    let mut action = None;

    org_node_frame(ui, header_rect, false, header_response.hovered() || attention, |ui| {
        // 留白统一交给 org_node_frame 上下各 8px 的对称内边距控制；这里只收紧
        // 两行之间的间距和每行的最小交互高度，避免第 2 行被顶到贴底边。
        ui.spacing_mut().item_spacing.y = HEADER_ITEM_SPACING_Y;
        ui.spacing_mut().interact_size.y = HEADER_INTERACT_H;
        // Row 1: provider logo + bold role name (hover reveals the full name).
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(5., 0.);
            let (logo_rect, _) = ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
            paint_provider_logo(ui, role.provider, logo_rect);
            ui.add(
                Label::new(RichText::new(&role.name).size(12.5).strong().color(palette.ink))
                    .truncate(),
            )
            .on_hover_text(role.name.clone());
        });
        // Row 2: status dot + status text + model name.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(5., 0.);
            let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.5, color);
            ui.label(RichText::new(status_text(language, role)).size(10.5).color(color));
            let model = role
                .model
                .as_deref()
                .filter(|model| !model.is_empty())
                .unwrap_or_else(|| role.provider.label());
            ui.add(Label::new(RichText::new(model).size(10.).color(palette.muted)).truncate());
        });
        // Row 3 (only when needed): worktree branch + rework pill.
        if has_badges(role) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(5., 0.);
                if let Some(branch) = role.worktree_branch.as_deref().filter(|branch| !branch.is_empty()) {
                    ui.add(
                        Label::new(
                            RichText::new(branch)
                                .monospace()
                                .size(9.5)
                                .color(palette.muted),
                        )
                        .truncate(),
                    )
                    .on_hover_text(branch);
                }
                if role.rework_count > 0 {
                    status_pill(
                        ui,
                        &language.format("返工 {count} 次", &[("count", &role.rework_count.to_string())]),
                        palette.soft,
                        palette.warn,
                    );
                }
            });
        }
    });

    let role_click = || LiveOrgChartAction::Role {
        dispatch_id: role.dispatch_id.clone(),
        member_id: role.member_id.clone(),
        name: role.name.clone(),
    };

    let first_card_top = header_rect.bottom() + TASK_CARD_TOP_GAP;
    let mut next_y = first_card_top;
    if role.tasks.is_empty() {
        // Pale placeholder card, aligned with the real task cards below.
        ui.painter().vline(
            rect.center().x,
            header_rect.bottom()..=first_card_top,
            Stroke::new(1., palette.line),
        );
        let card_rect = Rect::from_min_size(
            egui::pos2(rect.left(), next_y),
            vec2(rect.width(), EMPTY_CARD_H),
        );
        if ui.is_rect_visible(card_rect) {
            ui.painter().rect(
                card_rect,
                7.,
                palette.soft,
                Stroke::new(1., palette.line),
                StrokeKind::Inside,
            );
            ui.painter().text(
                card_rect.center(),
                egui::Align2::CENTER_CENTER,
                language.text("等待任务派发"),
                FontId::proportional(10.5),
                palette.muted,
            );
        }
    } else {
        let visible = visible_task_count(role, expanded);
        let inset = TASK_CARD_INSET.min(rect.width() * 0.25);
        let spine_x = rect.left() + inset * 0.4;
        let stroke = Stroke::new(1., palette.line);
        let mut spine_y = header_rect.bottom();
        for (index, task) in role.tasks.iter().take(visible).enumerate() {
            let card_rect = Rect::from_min_size(
                egui::pos2(rect.left() + inset, next_y),
                vec2(rect.width() - inset, TASK_CARD_H),
            );
            let branch_y = card_rect.center().y;
            ui.painter().vline(spine_x, spine_y..=branch_y, stroke);
            ui.painter()
                .hline(spine_x..=card_rect.left(), branch_y, stroke);
            spine_y = branch_y;
            let id =
                ui.make_persistent_id(("live org task", &role.member_id, index, &task.task_id));
            if paint_task_card(ui, card_rect, task, language, palette, id) {
                // 具体任务卡片走详情弹窗；只有主卡才直接跳转到角色 Tab。
                action = Some(LiveOrgChartAction::Task {
                    dispatch_id: role.dispatch_id.clone(),
                    member_id: role.member_id.clone(),
                    role_name: role.name.clone(),
                    task: task.clone(),
                });
            }
            if let Some((now, return_pulses)) = task_pulses {
                let pulse = match task.status.as_str() {
                    "working" | "reworking" => {
                        let color = if task.status == "reworking" {
                            palette.warn
                        } else {
                            palette.accent
                        };
                        let phase = (now / DOWN_PULSE_CYCLE_SECS + index as f64 * 0.19).fract();
                        Some((phase as f32, color))
                    }
                    "completed" => return_pulses
                        .get(&task.task_id)
                        .and_then(|&deadline| org_return_pulse_phase(now, deadline))
                        .map(|phase| (phase, palette.online)),
                    _ => None,
                };
                if let Some((phase, color)) = pulse {
                    let path = org_pulse_path(
                        spine_x,
                        header_rect.bottom(),
                        branch_y,
                        card_rect.left(),
                        branch_y,
                    );
                    let (point, _) = org_pulse_sample(&path, phase);
                    if ui.clip_rect().intersects(Rect::from_two_pos(
                        egui::pos2(spine_x, header_rect.bottom()),
                        egui::pos2(card_rect.left(), branch_y),
                    )) {
                        paint_pulse_dot(ui.painter(), point, color);
                        ui.ctx().request_repaint();
                    }
                }
            }
            next_y += TASK_CARD_H + TASK_CARD_GAP;
        }
    }

    // Lightweight full-width toggle, tucked directly under the last card.
    if role.tasks.len() > TASK_PREVIEW_LIMIT {
        let label = if expanded {
            language.text("收起").to_owned()
        } else {
            language.format(
                "查看更多 (+{count})",
                &[("count", &(role.tasks.len() - TASK_PREVIEW_LIMIT).to_string())],
            )
        };
        let toggle_rect = Rect::from_min_size(
            egui::pos2(rect.left(), next_y),
            vec2(rect.width(), TOGGLE_H),
        );
        let toggle_response = ui.interact(
            toggle_rect,
            ui.make_persistent_id(("live org toggle", &role.member_id)),
            egui::Sense::click(),
        );
        if ui.is_rect_visible(toggle_rect) {
            let galley = ui
                .painter()
                .layout_no_wrap(label, FontId::proportional(10.5), palette.accent);
            let pos = egui::pos2(
                toggle_rect.center().x - galley.size().x * 0.5,
                toggle_rect.center().y - galley.size().y * 0.5,
            );
            ui.painter().galley(pos, galley, palette.accent);
        }
        if toggle_response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            action = Some(LiveOrgChartAction::ToggleExpand(role.member_id.clone()));
        }
    }

    if action.is_none()
        && header_response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        action = Some(role_click());
    }
    action
}

/// Render the full live chart. Returns the first interaction that happened
/// this frame, if any.
pub(super) fn render_live_org_chart(
    ui: &mut Ui,
    org: &LiveTeamOrg,
    language: Language,
    expanded: &HashSet<String>,
    return_pulses: &HashMap<String, f64>,
    task_return_pulses: &HashMap<String, f64>,
) -> Option<LiveOrgChartAction> {
    let palette = Palette::of(ui);
    let width = ui.available_width().max(1.);
    let (manager_row, _) =
        ui.allocate_exact_size(vec2(width, LIVE_MANAGER_H), egui::Sense::hover());
    let manager_rect = Rect::from_center_size(
        manager_row.center(),
        vec2(LIVE_MANAGER_W.min(width), LIVE_MANAGER_H),
    );
    let manager_response = ui.interact(
        manager_rect,
        ui.make_persistent_id("live org manager"),
        egui::Sense::click(),
    );
    let manager_kind = org_status_kind(&org.manager.status, false);
    let manager_color = status_color(manager_kind, palette);
    org_node_frame(ui, manager_rect, true, manager_response.hovered(), |ui| {
        // Four compact rows with a tight vertical rhythm leave comfortable
        // breathing room inside the taller live-only frame.
        ui.spacing_mut().item_spacing.y = 1.;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(6., 0.);
            let (logo_rect, _) = ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
            paint_provider_logo(ui, org.manager.provider, logo_rect);
            ui.add(
                Label::new(
                    RichText::new(&org.manager.name)
                        .size(12.5)
                        .strong()
                        .color(palette.ink),
                )
                .truncate(),
            );
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(6., 0.);
            let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.5, manager_color);
            status_pill(
                ui,
                language.text(&org.manager.status_label),
                palette.tint,
                manager_color,
            );
        });
        let model = org
            .manager
            .model
            .as_deref()
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| org.manager.provider.label());
        ui.add(
            Label::new(
                RichText::new(format!("{} · {}", org.manager.provider.label(), model))
                    .size(10.5)
                    .color(palette.muted),
            )
            .truncate(),
        );
        ui.add(
            Label::new(RichText::new(&org.team_name).size(10.).color(palette.muted)).truncate(),
        );
    });
    let mut action = manager_response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(language.text("点击跳转到 Master 会话"))
        .clicked()
        .then_some(LiveOrgChartAction::Manager);

    if org.roles.is_empty() {
        ui.add_space(18.);
        centered(ui, 480., |ui| {
            ui.label(
                RichText::new(language.text("需求定型并派发后，执行角色与任务将在此动态出现"))
                    .size(12.)
                    .color(palette.muted),
            );
        });
        return action;
    }

    let peer_count = org.roles.len();
    let gaps = (peer_count - 1) as f32 * ORG_GAP_X;
    let node_w = ((width - gaps) / peer_count as f32)
        .clamp(LIVE_ROLE_MIN_W.min(width), LIVE_ROLE_MAX_W);
    let row_width = peer_count as f32 * node_w + gaps;
    // Allocate the row for the tallest *column* (header + stacked task cards),
    // not for a single card, so an expanded role never clips its tail.
    let max_column_h = org
        .roles
        .iter()
        .map(|role| role_column_height(role, expanded.contains(&role.member_id)))
        .fold(0.0_f32, f32::max);
    let stroke = Stroke::new(1.5, palette.line);
    // One coordinate system for all three path segments. The trunk is painted
    // here, outside the horizontal ScrollArea; the rail and branches are painted
    // inside it with the very same numbers so a pulse never jumps at the seam.
    let rail_y = ui.available_rect_before_wrap().top() + ORG_TRUNK / 2.;
    let row_top = rail_y - ORG_TRUNK / 2.;
    // Top midpoint of every role's *main* card, where the branch line and both
    // pulse directions terminate. Task cards below never move this anchor.
    let role_top_y = row_top + ORG_TRUNK;
    // The rail/branch/card geometry lives inside a horizontal ScrollArea, whose
    // child UI is shifted left by its scroll offset. Read that same state so the
    // Master-side trunk pulse and the scrolled card share one x coordinate.
    let scroll_id = ui.make_persistent_id(egui::Id::new("live team org roles"));
    let scroll_x = egui::containers::scroll_area::State::load(ui.ctx(), scroll_id)
        .map(|state| state.offset.x)
        .unwrap_or(0.);
    let row_left = ui.available_rect_before_wrap().left() - scroll_x;
    let first_center_x = row_left + (row_width.max(width) - row_width + node_w) * 0.5;
    let last_center_x = first_center_x + row_width - node_w;
    let master_cx = manager_rect.center().x;
    let master_bottom = manager_rect.bottom();

    ui.painter().line_segment(
        [
            egui::pos2(master_cx, master_bottom),
            egui::pos2(master_cx, rail_y),
        ],
        stroke,
    );

    let now = ui.ctx().input(|input| input.time);
    let motion = motion_allowed(ui.ctx());
    let mut active_pulse = false;
    let mut outer_pulses: Vec<(OrgPulsePoint, Color32)> = Vec::new();
    let mut inner_pulses: Vec<(OrgPulsePoint, Color32)> = Vec::new();

    for (column, role) in org.roles.iter().enumerate() {
        let x = first_center_x + column as f32 * (node_w + ORG_GAP_X);
        let path = org_pulse_path(master_cx, master_bottom, rail_y, x, role_top_y);
        let has_up = return_pulses
            .get(&role.member_id)
            .is_some_and(|deadline| *deadline > now);
        active_pulse |= has_up || matches!(role.status.as_str(), "working" | "reworking");
        if !motion {
            continue;
        }

        // Downward dispatch/work pulse: loops while the role is working.
        if matches!(role.status.as_str(), "working" | "reworking") {
            let kind = org_status_kind(&role.status, role.needs_attention);
            let color = if role.status == "reworking" {
                palette.warn
            } else {
                status_color(kind, palette)
            };
            let t = ((now / DOWN_PULSE_CYCLE_SECS) + column as f64 * 0.19) % 1.0;
            let (point, segment) = org_pulse_sample(&path, t as f32);
            if segment == 0 {
                outer_pulses.push((point, color));
            } else {
                inner_pulses.push((point, color));
            }
        }

        // Upward completion-report pulse: reverse the same path (role → Master)
        // twice inside its short lifetime.
        if let Some(phase) = return_pulses
            .get(&role.member_id)
            .and_then(|&deadline| org_return_pulse_phase(now, deadline))
        {
            let (point, segment) = org_pulse_sample(&path, phase);
            if segment == 0 {
                outer_pulses.push((point, palette.online));
            } else {
                inner_pulses.push((point, palette.online));
            }
        }
    }
    for (point, color) in outer_pulses {
        paint_pulse_dot(&ui.painter(), point, color);
    }

    let peer_action = egui::ScrollArea::horizontal()
        .id_salt("live team org roles")
        .scroll_source(SCROLL_SOURCE)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let (_row, _) = ui.allocate_exact_size(
                vec2(row_width.max(width), ORG_TRUNK + max_column_h),
                egui::Sense::hover(),
            );
            ui.painter().hline(first_center_x..=last_center_x, rail_y, stroke);
            let mut clicked = None;
            for (column, role) in org.roles.iter().enumerate() {
                let x = first_center_x + column as f32 * (node_w + ORG_GAP_X);
                let is_expanded = expanded.contains(&role.member_id);
                let column_h = role_column_height(role, is_expanded);
                let rect = Rect::from_min_size(
                    egui::pos2(x - node_w * 0.5, role_top_y),
                    vec2(node_w, column_h),
                );
                ui.painter().vline(x, rail_y..=rect.top(), stroke);
                if ui.is_rect_visible(rect) {
                    if let Some(node_action) = paint_live_role(
                        ui,
                        rect,
                        role,
                        language,
                        is_expanded,
                        motion.then_some((now, task_return_pulses)),
                    ) {
                        clicked = Some(node_action);
                    }
                }
            }
            for (point, color) in inner_pulses {
                paint_pulse_dot(&ui.painter(), point, color);
            }
            clicked
        })
        .inner;
    if active_pulse && motion {
        // Only animate while something is actually moving; a settled chart
        // must not keep the UI loop awake.
        ui.ctx().request_repaint();
    }
    if action.is_none() {
        action = peer_action;
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_preview_limit_is_three() {
        assert_eq!(TASK_PREVIEW_LIMIT, 3);
    }

    #[test]
    fn org_pulse_path_samples_are_continuous_in_both_directions() {
        // Master bottom (0,100) → rail (0,50) → (200,50) → role top (200,0).
        let path = org_pulse_path(0., 100., 50., 200., 0.);
        assert_eq!(path.1, [50., 200., 50.]);

        let start = org_pulse_sample(&path, 0.0);
        assert_eq!(start.0, OrgPulsePoint { x: 0., y: 100. });
        assert_eq!(start.1, 0, "t=0 must sit on the vertical trunk");

        let mid = org_pulse_sample(&path, 0.5);
        assert_eq!(mid.0, OrgPulsePoint { x: 100., y: 50. });
        assert_eq!(mid.1, 1, "t=0.5 must sit on the horizontal rail");

        let end = org_pulse_sample(&path, 1.0);
        assert_eq!(end.0, OrgPulsePoint { x: 200., y: 0. });
        assert_eq!(end.1, 2, "t=1 must sit on the role branch");

        // No jump where the trunk painter hands over to the scroll-area painter.
        let seam = org_pulse_sample(&path, 50. / 300.);
        assert_eq!(seam.0, OrgPulsePoint { x: 0., y: 50. });
        let after_seam = org_pulse_sample(&path, 51. / 300.).0;
        assert!((after_seam.x - 1.).abs() < 1e-4, "{after_seam:?}");
        assert!((after_seam.y - 50.).abs() < 1e-4, "{after_seam:?}");

        // Completion reports walk the same path backwards: progress 0 starts at
        // the role, progress 1 ends at Master.
        assert_eq!(org_pulse_sample(&path, 1.0).0, OrgPulsePoint { x: 200., y: 0. });
        assert_eq!(org_pulse_sample(&path, 0.0).0, OrgPulsePoint { x: 0., y: 100. });

        // A role directly beneath Master has a zero-length rail; sampling still
        // covers the full path without a discontinuity.
        let aligned = org_pulse_path(0., 100., 50., 0., 0.);
        assert_eq!(aligned.1, [50., 0., 50.]);
        assert_eq!(org_pulse_sample(&aligned, 0.5).0, OrgPulsePoint { x: 0., y: 50. });
        assert_eq!(org_pulse_sample(&aligned, 0.75).0, OrgPulsePoint { x: 0., y: 25. });
        assert_eq!(org_pulse_sample(&aligned, 1.0).0, OrgPulsePoint { x: 0., y: 0. });
    }

    #[test]
    fn live_manager_frame_fits_four_content_rows() {
        // `org_node_frame` insets by shrink2(vec2(10., 8.)) → 16px of vertical
        // chrome. The live node packs logo+name, status pill, engine·model and
        // team name with a 1px tightened row gap.
        let chrome = 16.;
        let header = 16.; // 16x16 provider logo row
        let status = 16.; // 11.5pt pill with its 2px vertical margin
        let model = 14.; // 10.5pt label
        let team = 13.; // 10pt label
        let gaps = 3.; // three 1px gaps
        let used = chrome + header + status + model + team + gaps;
        assert!(
            LIVE_MANAGER_H > used + 8.,
            "LIVE_MANAGER_H={LIVE_MANAGER_H} must leave comfortable bottom padding, used={used}"
        );
        assert!(LIVE_MANAGER_W >= 256.);
    }

    fn role_with_tasks(task_count: usize) -> LiveOrgRole {
        let tasks = (0..task_count)
            .map(|index| LiveOrgTask {
                task_id: format!("t{index}"),
                title: format!("任务 {index}"),
                status: if index % 2 == 0 {
                    "waiting_deps".into()
                } else {
                    "working".into()
                },
                deps_titles: vec!["Design".into(), "API".into()],
                result_summary: None,
                spec: None,
                files_modified: Vec::new(),
                rework_count: 0,
            })
            .collect();
        LiveOrgRole {
            member_id: "test".into(),
            name: "测试".into(),
            provider: Provider::Codex,
            model: None,
            reasoning_effort: None,
            dispatch_id: None,
            conversation_id: None,
            status: "waiting_deps".into(),
            rework_count: 0,
            worktree_branch: None,
            needs_attention: false,
            tasks,
        }
    }

    #[test]
    fn role_header_height_fits_content_without_clipping() {
        // 紧凑排版：框内上下对称各 8px，两行之间 3px，每行最小交互高度 18px。
        assert_eq!(HEADER_ITEM_SPACING_Y, 3.);
        assert_eq!(HEADER_INTERACT_H, 18.);
        assert_eq!(CARD_PAD_Y, 16.);
        assert!(
            HEADER_INTERACT_H >= HEADER_ROW_H.max(STATUS_ROW_H),
            "18px 的交互行高必须容纳 16px 的 logo / 状态行"
        );

        let role = role_with_tasks(0);
        let plain = role_header_height(&role);
        assert!(
            (54. ..=60.).contains(&plain),
            "无徽章主卡高度应在 54~60px：{plain}"
        );
        let plain_content = CARD_PAD_Y + HEADER_INTERACT_H + HEADER_ITEM_SPACING_Y + HEADER_INTERACT_H;
        assert!(
            plain >= plain_content && plain - plain_content <= 4.,
            "两行内容 {plain_content} 必须完整容纳且上下留白均衡：{plain}"
        );

        let mut with_branch = role.clone();
        with_branch.worktree_branch = Some("feature/style-b".into());
        let mut with_rework = role.clone();
        with_rework.rework_count = 2;
        let badged = role_header_height(&with_branch);
        assert_eq!(badged, role_header_height(&with_rework));
        assert!(
            (74. ..=82.).contains(&badged),
            "有徽章主卡高度应在 74~82px：{badged}"
        );
        let badge_content = plain_content + HEADER_ITEM_SPACING_Y + BADGE_ROW_H;
        assert!(
            badged >= badge_content && badged - badge_content <= 4.,
            "徽章行不能被裁切且留白均衡：content={badge_content}, height={badged}"
        );
        assert_eq!(badged - plain, ROLE_HEADER_BADGE_H);
        assert_eq!(badged - plain, HEADER_ITEM_SPACING_Y + BADGE_ROW_H);
        assert!(!has_badges(&role));
        assert!(has_badges(&with_branch));
        assert!(has_badges(&with_rework));
    }

    #[test]
    fn role_column_height_accumulates_every_style_b_piece() {
        let empty = role_with_tasks(0);
        assert_eq!(
            role_column_height(&empty, false),
            role_header_height(&empty) + TASK_CARD_TOP_GAP + EMPTY_CARD_H + COLUMN_BOTTOM_PAD,
            "无任务：占位小卡片也必须完整容纳"
        );

        let one = role_with_tasks(1);
        assert_eq!(
            role_column_height(&one, false),
            role_header_height(&one) + TASK_CARD_TOP_GAP + TASK_CARD_H + COLUMN_BOTTOM_PAD
        );
        assert!(role_column_height(&one, false) > role_column_height(&empty, false));

        let three = role_with_tasks(3);
        assert_eq!(
            role_column_height(&three, false),
            role_header_height(&three)
                + TASK_CARD_TOP_GAP
                + 3. * TASK_CARD_H
                + 2. * TASK_CARD_GAP
                + COLUMN_BOTTOM_PAD
        );
        // Exactly three tasks is the preview limit: no toggle button yet.
        assert_eq!(
            role_column_height(&three, false),
            role_column_height(&three, true)
        );

        let five = role_with_tasks(5);
        let collapsed = role_column_height(&five, false);
        let expanded = role_column_height(&five, true);
        assert_eq!(
            collapsed,
            role_header_height(&five)
                + TASK_CARD_TOP_GAP
                + 3. * TASK_CARD_H
                + 2. * TASK_CARD_GAP
                + TASK_CARD_GAP
                + TOGGLE_H
                + COLUMN_BOTTOM_PAD
        );
        assert_eq!(
            expanded,
            role_header_height(&five)
                + TASK_CARD_TOP_GAP
                + 5. * TASK_CARD_H
                + 4. * TASK_CARD_GAP
                + TASK_CARD_GAP
                + TOGGLE_H
                + COLUMN_BOTTOM_PAD
        );
        assert!(expanded > collapsed, "展开后列必须更高：{expanded} <= {collapsed}");
        assert_eq!(expanded - collapsed, 2. * (TASK_CARD_H + TASK_CARD_GAP));

        let mut badged = five.clone();
        badged.worktree_branch = Some("feature/style-b".into());
        assert_eq!(
            role_column_height(&badged, true) - expanded,
            ROLE_HEADER_BADGE_H,
            "徽章只影响主卡高度，不影响任务堆叠"
        );
    }

    #[test]
    fn role_column_height_grows_monotonically_with_task_count() {
        let mut previous_collapsed = 0.;
        let mut previous_expanded = 0.;
        for count in 0..=8 {
            let role = role_with_tasks(count);
            let collapsed = role_column_height(&role, false);
            let expanded = role_column_height(&role, true);
            // Collapsed height plateaus after the 3-card preview limit (only
            // the "+N" counter changes), so it must never shrink.
            assert!(
                collapsed >= previous_collapsed,
                "任务数 {count} 的折叠高度回退：{collapsed} < {previous_collapsed}"
            );
            // Expanding always reveals one more real card, so it grows strictly.
            assert!(
                expanded > previous_expanded,
                "任务数 {count} 的展开高度未增长：{expanded} <= {previous_expanded}"
            );
            assert!(
                expanded >= collapsed,
                "任务数 {count} 的展开高度不应小于折叠高度"
            );
            previous_collapsed = collapsed;
            previous_expanded = expanded;
        }
        let many = role_with_tasks(8);
        assert!(
            role_column_height(&many, true) > role_column_height(&many, false),
            "超出预览上限后展开必须增加真实卡片空间"
        );
    }

    #[test]
    fn expanded_column_contains_last_card_toggle_and_bottom_pad() {
        let role = role_with_tasks(5);
        let visible = visible_task_count(&role, true);
        assert_eq!(visible, 5);
        let last_card_bottom = role_header_height(&role)
            + TASK_CARD_TOP_GAP
            + (visible - 1) as f32 * (TASK_CARD_H + TASK_CARD_GAP)
            + TASK_CARD_H;
        let toggle_bottom = last_card_bottom + TASK_CARD_GAP + TOGGLE_H;
        let column = role_column_height(&role, true);
        assert_eq!(column, toggle_bottom + COLUMN_BOTTOM_PAD);
        assert!(last_card_bottom < column, "最后一张任务卡不能被裁切");
        assert!(toggle_bottom < column, "收起按钮不能被裁切");
    }

    #[test]
    fn pulse_anchor_stays_on_role_header_top_for_any_task_count() {
        let top = 42.;
        let path = org_pulse_path(0., 100., 50., 200., top);
        assert_eq!(org_pulse_sample(&path, 1.).0, OrgPulsePoint { x: 200., y: top });
        let empty = role_with_tasks(0);
        let many = role_with_tasks(5);
        assert_eq!(role_header_height(&empty), role_header_height(&many));
        assert!(role_column_height(&many, true) > role_column_height(&empty, false));
    }
}
