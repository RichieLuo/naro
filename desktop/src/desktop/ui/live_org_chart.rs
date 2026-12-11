//! Real-time team organisation chart for the `团队架构` sub-tab.
//!
//! Geometry and connections share the canvas coordinate system, including
//! when a narrow vertical chart needs horizontal scrolling.

use super::effort_wave::motion_allowed;
use super::team_workspace::{
    TEAM_LAYOUT_BUTTON_GAP, THIN_SCROLL_CLEARANCE, org_status_kind, status_color, team_icon_button,
    thin_team_scroll_style,
};
use super::teams::{org_node_frame, status_pill};
use super::*;
use crate::desktop::team_workspace::{ORG_RETURN_PULSE_SECS, OrgChartOrientation};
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

#[derive(Clone, Copy)]
pub(super) struct CubicBezier([egui::Pos2; 4]);

impl CubicBezier {
    pub(super) fn eval(self, t: f32) -> egui::Pos2 {
        let [a, b, c, d] = self.0;
        let ab = a.lerp(b, t);
        let bc = b.lerp(c, t);
        let cd = c.lerp(d, t);
        ab.lerp(bc, t).lerp(bc.lerp(cd, t), t)
    }

    fn polyline(self) -> [egui::Pos2; 49] {
        std::array::from_fn(|index| self.eval(index as f32 / 48.))
    }

    fn bounds(self) -> Rect {
        Rect::from_points(&self.0)
    }

    pub(super) fn paint(self, painter: &egui::Painter, origin: egui::Vec2, stroke: Stroke) {
        painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
            self.0.map(|point| point + origin),
            false,
            Color32::TRANSPARENT,
            stroke,
        ));
    }
}

fn sample_arc_length(points: &[egui::Pos2; 49], fraction: f32) -> egui::Pos2 {
    if fraction <= 0. {
        return points[0];
    }
    if fraction >= 1. {
        return points[48];
    }
    let lengths: [f32; 48] = std::array::from_fn(|index| points[index].distance(points[index + 1]));
    let mut remaining = fraction * lengths.iter().sum::<f32>();
    for (index, distance) in lengths.into_iter().enumerate() {
        if distance > 0. && remaining <= distance {
            return points[index].lerp(points[index + 1], remaining / distance);
        }
        remaining -= distance;
    }
    points[48]
}

fn paint_pulse_dot(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    painter.circle_filled(center, 7., color.gamma_multiply(0.18));
    painter.circle_filled(center, 4.2, color.gamma_multiply(0.42));
    painter.circle_filled(center, 2.1, color);
}

// Style B metrics: a compact role header plus a vertical stack of independent
// task cards. Every value is consumed by both the painter and the height
// helpers below, so an expanded stack fits in either direction.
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
const TASK_CARD_INSET: f32 = 24.;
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
    ROLE_HEADER_BASE_H
        + if has_badges(role) {
            ROLE_HEADER_BADGE_H
        } else {
            0.
        }
}

/// How many task cards are visible for a role in the current expand state.
fn visible_task_count(role: &LiveOrgRole, expanded: bool) -> usize {
    if expanded {
        role.tasks.len()
    } else {
        role.tasks.len().min(TASK_PREVIEW_LIMIT)
    }
}

const CHART_PAD_X: f32 = 10.;
const HORIZONTAL_GAP: f32 = 24.;
const HORIZONTAL_ROW_GAP: f32 = 34.;
const MASTER_TO_FIRST_ROW: f32 = 54.;
const VERTICAL_GAP: f32 = 36.;
const VERTICAL_ROW_GAP: f32 = 20.;
const VERTICAL_MIN_COLUMNS: [f32; 3] = [160., 164., 176.];

fn task_stack_height(role: &LiveOrgRole, expanded: bool) -> f32 {
    let visible = visible_task_count(role, expanded);
    let cards = if visible == 0 {
        EMPTY_CARD_H
    } else {
        visible as f32 * TASK_CARD_H + (visible - 1) as f32 * TASK_CARD_GAP
    };
    let toggle = if role.tasks.len() > TASK_PREVIEW_LIMIT {
        TASK_CARD_GAP + TOGGLE_H
    } else {
        0.
    };
    cards + toggle
}

fn role_column_height(role: &LiveOrgRole, expanded: bool) -> f32 {
    role_header_height(role)
        + TASK_CARD_TOP_GAP
        + task_stack_height(role, expanded)
        + COLUMN_BOTTOM_PAD
}

struct RoleGeometry {
    header: Rect,
    task_cards: Vec<Rect>,
    toggle: Option<Rect>,
}

fn role_geometry(
    header: Rect,
    task_origin: egui::Pos2,
    task_width: f32,
    role: &LiveOrgRole,
    expanded: bool,
) -> RoleGeometry {
    let visible = visible_task_count(role, expanded);
    let card_height = if visible == 0 {
        EMPTY_CARD_H
    } else {
        TASK_CARD_H
    };
    let task_cards = (0..visible.max(1))
        .map(|index| {
            Rect::from_min_size(
                task_origin + vec2(0., index as f32 * (card_height + TASK_CARD_GAP)),
                vec2(task_width, card_height),
            )
        })
        .collect();
    let toggle = (role.tasks.len() > TASK_PREVIEW_LIMIT).then(|| {
        Rect::from_min_size(
            task_origin + vec2(0., visible as f32 * (TASK_CARD_H + TASK_CARD_GAP)),
            vec2(task_width, TOGGLE_H),
        )
    });
    RoleGeometry {
        header,
        task_cards,
        toggle,
    }
}

struct ChartGeometry {
    size: egui::Vec2,
    manager: Rect,
    roles: Vec<RoleGeometry>,
}

pub(super) struct HorizontalCardGeometry {
    pub(super) size: egui::Vec2,
    pub(super) manager: Rect,
    pub(super) cards: Vec<Rect>,
}

/// Positions the Master and member cards. The second height from `heights`
/// includes any content below the member's card that the next row must clear.
pub(super) fn horizontal_card_geometry(
    width: f32,
    manager_size: egui::Vec2,
    card_widths: egui::Rangef,
    card_count: usize,
    heights: impl Fn(usize) -> (f32, f32),
) -> HorizontalCardGeometry {
    let pad = CHART_PAD_X.min(width * 0.1);
    let available = width - 2. * pad;
    let manager = Rect::from_center_size(
        egui::pos2(width * 0.5, manager_size.y * 0.5),
        vec2(available.min(manager_size.x), manager_size.y),
    );
    let role_count = card_count.max(1);
    let capacity = (((available + HORIZONTAL_GAP) / (card_widths.min + HORIZONTAL_GAP)) as usize)
        .clamp(1, role_count);
    let rows = role_count.div_ceil(capacity);
    // Keep the smallest row count the width allows and avoid an isolated last
    // card when the same number of rows can be filled more evenly.
    let columns = role_count.div_ceil(rows);
    let gaps = (columns - 1) as f32 * HORIZONTAL_GAP;
    let card_width = ((available - gaps) / columns as f32).min(card_widths.max);
    let mut cards = Vec::with_capacity(card_count);
    let mut y = manager.bottom() + MASTER_TO_FIRST_ROW;
    let mut bottom = manager.bottom();
    for first in (0..card_count).step_by(columns) {
        let count = columns.min(card_count - first);
        let row_width = count as f32 * card_width + (count - 1) as f32 * HORIZONTAL_GAP;
        let start_x = (width - row_width) * 0.5;
        let mut row_height: f32 = 0.;
        for column in 0..count {
            let (header_height, full_height) = heights(first + column);
            let left = start_x + column as f32 * (card_width + HORIZONTAL_GAP);
            cards.push(Rect::from_min_size(
                egui::pos2(left, y),
                vec2(card_width, header_height),
            ));
            row_height = row_height.max(full_height);
        }
        bottom = y + row_height;
        y = bottom + HORIZONTAL_ROW_GAP;
    }
    HorizontalCardGeometry {
        size: vec2(width, bottom),
        manager,
        cards,
    }
}

fn horizontal_geometry(
    width: f32,
    roles: &[LiveOrgRole],
    expanded: &HashSet<String>,
) -> ChartGeometry {
    let layout = horizontal_card_geometry(
        width,
        vec2(LIVE_MANAGER_W, LIVE_MANAGER_H),
        egui::Rangef::new(LIVE_ROLE_MIN_W, LIVE_ROLE_MAX_W),
        roles.len(),
        |index| {
            let role = &roles[index];
            (
                role_header_height(role),
                role_column_height(role, expanded.contains(&role.member_id)),
            )
        },
    );
    let geometry = roles
        .iter()
        .zip(layout.cards)
        .map(|(role, header)| {
            let inset = TASK_CARD_INSET.min(header.width() * 0.22);
            role_geometry(
                header,
                egui::pos2(header.left() + inset, header.bottom() + TASK_CARD_TOP_GAP),
                header.width() - inset,
                role,
                expanded.contains(&role.member_id),
            )
        })
        .collect();
    ChartGeometry {
        size: layout.size,
        manager: layout.manager,
        roles: geometry,
    }
}

fn vertical_geometry(
    width: f32,
    roles: &[LiveOrgRole],
    expanded: &HashSet<String>,
) -> ChartGeometry {
    if roles.is_empty() {
        let manager = Rect::from_min_size(
            egui::pos2(CHART_PAD_X.min(width * 0.1), 0.),
            vec2((width * 0.8).min(LIVE_MANAGER_W), LIVE_MANAGER_H),
        );
        return ChartGeometry {
            size: vec2(width, LIVE_MANAGER_H),
            manager,
            roles: Vec::new(),
        };
    }
    let gutters = 2. * (CHART_PAD_X + VERTICAL_GAP);
    let min_width = VERTICAL_MIN_COLUMNS.iter().sum::<f32>() + gutters;
    let additional = (width - min_width).max(0.) / 3.;
    let [master_w, role_w, task_w] = [
        (VERTICAL_MIN_COLUMNS[0] + additional).min(LIVE_MANAGER_W),
        (VERTICAL_MIN_COLUMNS[1] + additional).min(LIVE_ROLE_MAX_W),
        (VERTICAL_MIN_COLUMNS[2] + additional).min(LIVE_ROLE_MAX_W),
    ];
    let manager = Rect::from_min_size(egui::pos2(CHART_PAD_X, 0.), vec2(master_w, LIVE_MANAGER_H));
    let role_x = manager.right() + VERTICAL_GAP;
    let task_x = role_x + role_w + VERTICAL_GAP;
    let mut y: f32 = 0.;
    let mut bottom = manager.bottom();
    let mut geometry = Vec::with_capacity(roles.len());
    for (index, role) in roles.iter().enumerate() {
        if index == 1 {
            y = y.max(manager.bottom() + 12.);
        }
        let expanded = expanded.contains(&role.member_id);
        let header = Rect::from_min_size(
            egui::pos2(role_x, y),
            vec2(role_w, role_header_height(role)),
        );
        geometry.push(role_geometry(
            header,
            egui::pos2(task_x, y),
            task_w,
            role,
            expanded,
        ));
        let row_bottom = y + header.height().max(task_stack_height(role, expanded));
        bottom = bottom.max(row_bottom);
        y = row_bottom + VERTICAL_ROW_GAP;
    }
    ChartGeometry {
        size: vec2(
            width.max(task_x + task_w + CHART_PAD_X),
            bottom + COLUMN_BOTTOM_PAD,
        ),
        manager,
        roles: geometry,
    }
}

fn sideways_curve(start: egui::Pos2, end: egui::Pos2) -> CubicBezier {
    let reach = (end.x - start.x) * 0.6;
    CubicBezier([start, start + vec2(reach, 0.), end - vec2(reach, 0.), end])
}

fn manager_connection(
    chart: &ChartGeometry,
    index: usize,
    orientation: OrgChartOrientation,
) -> CubicBezier {
    let manager = chart.manager;
    let header = chart.roles[index].header;
    if orientation == OrgChartOrientation::Vertical {
        let end = header.left_center();
        if index == 0 {
            return sideways_curve(egui::pos2(manager.right(), end.y), end);
        }
        let start = egui::pos2(
            manager.right() - 9. - ((index - 1) % 7) as f32 * 4.,
            manager.bottom(),
        );
        return CubicBezier([
            start,
            start + vec2(2., (end.y - start.y) * 0.62),
            end - vec2((end.x - start.x) * 0.48, 0.),
            end,
        ]);
    }

    horizontal_manager_curve(
        chart.size.x,
        manager,
        header,
        chart.roles.iter().map(|role| role.header),
    )
}

/// Connect a Master to a member below it. Headers are supplied in row order so
/// a rear branch can bend through the nearest gap in the first row.
pub(super) fn horizontal_manager_curve(
    width: f32,
    manager: Rect,
    header: Rect,
    mut headers: impl Iterator<Item = Rect>,
) -> CubicBezier {
    let start = manager.center_bottom();
    let end = header.center_top();
    let reach = (end.y - start.y) * 0.55;
    let mut curve = CubicBezier([start, start + vec2(0., reach), end - vec2(0., reach), end]);
    if let Some(first) = headers.next()
        && header.top() > first.top()
    {
        let mut previous = first;
        let mut gate_x = first.left() * 0.5;
        for next in headers.take_while(|rect| rect.top() == first.top()) {
            let gap = (previous.right() + next.left()) * 0.5;
            if (gap - end.x).abs() < (gate_x - end.x).abs() {
                gate_x = gap;
            }
            previous = next;
        }
        let right_gap = (previous.right() + width) * 0.5;
        if (right_gap - end.x).abs() < (gate_x - end.x).abs() {
            gate_x = right_gap;
        }
        // Shape rear branches through a first-row gap while preserving the
        // vertical arrival tangent at the destination.
        let mut lo = 0.;
        let mut hi = 1.;
        for _ in 0..12 {
            let t = (lo + hi) * 0.5;
            if curve.eval(t).y < first.center().y {
                lo = t;
            } else {
                hi = t;
            }
        }
        let t = (lo + hi) * 0.5;
        let first_control_weight = 3. * t * (1. - t) * (1. - t);
        if first_control_weight > 0. {
            curve.0[1].x =
                (curve.0[1].x + (gate_x - curve.eval(t).x) / first_control_weight).clamp(0., width);
        }
    }
    curve
}

fn task_connection(header: Rect, task: Rect, orientation: OrgChartOrientation) -> CubicBezier {
    let end = task.left_center();
    if orientation == OrgChartOrientation::Vertical {
        return sideways_curve(header.right_center(), end);
    }
    let inset = task.left() - header.left();
    let start = egui::pos2(header.left() + inset * 0.32, header.bottom());
    CubicBezier([
        start,
        start + vec2(0., (end.y - start.y) * 0.74),
        end - vec2(inset * 0.43, 0.),
        end,
    ])
}

/// What a click on the live chart should do. The caller owns all state changes.
pub(super) enum LiveOrgChartAction {
    Manager,
    SetOrientation(OrgChartOrientation),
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
            Stroke::new(
                1.,
                if hovered {
                    palette.accent
                } else {
                    palette.line
                },
            ),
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
        let title_clip =
            egui::Rect::from_x_y_ranges(x..=title_end, rect.y_range()).intersect(ui.clip_rect());
        let title_color = if hovered { palette.accent } else { palette.ink };
        ui.painter()
            .with_clip_rect(title_clip)
            .galley(title_pos, title_galley, title_color);
        if let Some(galley) = hint_galley {
            let hint_x = rect.right() - 9. - hint_w;
            let hint_pos = egui::pos2(hint_x, center_y - galley.size().y * 0.5);
            let hint_clip = egui::Rect::from_x_y_ranges(hint_x..=rect.right(), rect.y_range())
                .intersect(ui.clip_rect());
            ui.painter()
                .with_clip_rect(hint_clip)
                .galley(hint_pos, galley, palette.muted);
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
    if let Some(summary) = task
        .result_summary
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        hover.push_str(&format!("\n{summary}"));
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover)
        .clicked()
}

fn paint_live_role(
    ui: &mut Ui,
    origin: egui::Vec2,
    geometry: &RoleGeometry,
    role: &LiveOrgRole,
    language: Language,
    expanded: bool,
) -> Option<LiveOrgChartAction> {
    let palette = Palette::of(ui);
    let kind = org_status_kind(&role.status, role.needs_attention);
    let color = status_color(kind, palette);

    let header_rect = geometry.header.translate(origin);
    let header_response = ui.interact(
        header_rect,
        ui.make_persistent_id(("live org role", &role.member_id)),
        egui::Sense::click(),
    );
    let attention = role.needs_attention || role.status == "failed";
    let mut action = None;

    org_node_frame(
        ui,
        header_rect,
        false,
        header_response.hovered() || attention,
        |ui| {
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
                    Label::new(
                        RichText::new(&role.name)
                            .size(12.5)
                            .strong()
                            .color(palette.ink),
                    )
                    .truncate(),
                )
                .on_hover_text(role.name.clone());
            });
            // Row 2: status dot + status text + model name.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(5., 0.);
                let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, color);
                ui.label(
                    RichText::new(status_text(language, role))
                        .size(10.5)
                        .color(color),
                );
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
                    if let Some(branch) = role
                        .worktree_branch
                        .as_deref()
                        .filter(|branch| !branch.is_empty())
                    {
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
                            &language.format(
                                "返工 {count} 次",
                                &[("count", &role.rework_count.to_string())],
                            ),
                            palette.soft,
                            palette.warn,
                        );
                    }
                });
            }
        },
    );

    let role_click = || LiveOrgChartAction::Role {
        dispatch_id: role.dispatch_id.clone(),
        member_id: role.member_id.clone(),
        name: role.name.clone(),
    };

    if role.tasks.is_empty() {
        let card = geometry.task_cards[0].translate(origin);
        if ui.is_rect_visible(card) {
            ui.painter().rect(
                card,
                7.,
                palette.soft,
                Stroke::new(1., palette.line),
                StrokeKind::Inside,
            );
            ui.painter()
                .with_clip_rect(card.intersect(ui.clip_rect()))
                .text(
                    card.center(),
                    egui::Align2::CENTER_CENTER,
                    language.text("等待任务派发"),
                    FontId::proportional(10.5),
                    palette.muted,
                );
        }
    } else {
        for (task, card) in role.tasks.iter().zip(&geometry.task_cards) {
            let card = card.translate(origin);
            let id = ui.make_persistent_id(("live org task", &role.member_id, &task.task_id));
            if ui.is_rect_visible(card) && paint_task_card(ui, card, task, language, palette, id) {
                action = Some(LiveOrgChartAction::Task {
                    dispatch_id: role.dispatch_id.clone(),
                    member_id: role.member_id.clone(),
                    role_name: role.name.clone(),
                    task: task.clone(),
                });
            }
        }
    }

    if let Some(toggle_rect) = geometry.toggle.map(|rect| rect.translate(origin))
        && ui.is_rect_visible(toggle_rect)
    {
        let label = if expanded {
            language.text("收起").to_owned()
        } else {
            language.format(
                "查看更多 (+{count})",
                &[(
                    "count",
                    &(role.tasks.len() - TASK_PREVIEW_LIMIT).to_string(),
                )],
            )
        };
        let response = ui.interact(
            toggle_rect,
            ui.make_persistent_id(("live org toggle", &role.member_id)),
            egui::Sense::click(),
        );
        ui.painter()
            .with_clip_rect(toggle_rect.intersect(ui.clip_rect()))
            .text(
                toggle_rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.5),
                palette.accent,
            );
        if response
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

fn paint_manager(
    ui: &mut Ui,
    manager_rect: Rect,
    org: &LiveTeamOrg,
    language: Language,
) -> Option<LiveOrgChartAction> {
    let palette = Palette::of(ui);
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
        ui.add(Label::new(RichText::new(&org.team_name).size(10.).color(palette.muted)).truncate());
    });
    manager_response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(language.text("点击跳转到 Master 会话"))
        .clicked()
        .then_some(LiveOrgChartAction::Manager)
}

fn paint_orientation_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    orientation: OrgChartOrientation,
    color: Color32,
) {
    let point = |x, y| {
        center
            + match orientation {
                OrgChartOrientation::Horizontal => vec2(x, y),
                OrgChartOrientation::Vertical => vec2(y, x),
            }
    };
    let stroke = Stroke::new(1.25, color);
    painter.line_segment([point(-4., 2.5), point(0., -1.5)], stroke);
    painter.line_segment([point(4., 2.5), point(0., -1.5)], stroke);
    for (x, y) in [(0., -3.5), (-4.5, 4.), (4.5, 4.)] {
        painter.rect_stroke(
            Rect::from_center_size(point(x, y), vec2(4., 3.)),
            1.,
            stroke,
            StrokeKind::Middle,
        );
    }
}

fn orientation_switcher(
    ui: &mut Ui,
    language: Language,
    current: OrgChartOrientation,
) -> Option<OrgChartOrientation> {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 24.),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = TEAM_LAYOUT_BUTTON_GAP;
            let mut clicked = None;
            for (direction, labels) in [
                (
                    OrgChartOrientation::Vertical,
                    ["纵向", "Vertical", "縦方向"],
                ),
                (
                    OrgChartOrientation::Horizontal,
                    ["横向", "Horizontal", "横方向"],
                ),
            ] {
                let label = match language {
                    Language::Chinese => labels[0],
                    Language::English => labels[1],
                    Language::Japanese => labels[2],
                };
                if team_icon_button(ui, current == direction, label, |painter, center, color| {
                    paint_orientation_icon(painter, center, direction, color);
                }) {
                    clicked = Some(direction);
                }
            }
            clicked
        },
    )
    .inner
}

fn paint_connection(
    painter: &egui::Painter,
    curve: CubicBezier,
    origin: egui::Vec2,
    stroke: Stroke,
    pulses: impl Iterator<Item = (f32, Color32)>,
) -> bool {
    if !painter
        .clip_rect()
        .intersects(curve.bounds().translate(origin).expand(7.))
    {
        return false;
    }
    curve.paint(painter, origin, stroke);
    let mut pulses = pulses.peekable();
    if pulses.peek().is_none() {
        return false;
    }
    let path = curve.polyline();
    for (fraction, color) in pulses {
        paint_pulse_dot(painter, sample_arc_length(&path, fraction) + origin, color);
    }
    true
}

fn connection_pulses(
    now: Option<f64>,
    deadline: Option<f64>,
    working_color: Option<Color32>,
    return_color: Color32,
    index: usize,
) -> impl Iterator<Item = (f32, Color32)> {
    let down = now.zip(working_color).map(|(now, color)| {
        (
            ((now / DOWN_PULSE_CYCLE_SECS + index as f64 * 0.19).fract()) as f32,
            color,
        )
    });
    let up = now
        .zip(deadline)
        .and_then(|(now, deadline)| org_return_pulse_phase(now, deadline))
        .map(|phase| (phase, return_color));
    down.into_iter().chain(up)
}

fn working_pulse_color(status: &str, palette: Palette) -> Option<Color32> {
    match status {
        "reworking" => Some(palette.warn),
        "working" => Some(palette.accent),
        _ => None,
    }
}

fn paint_chart_canvas(
    ui: &mut Ui,
    org: &LiveTeamOrg,
    language: Language,
    orientation: OrgChartOrientation,
    chart: &ChartGeometry,
    expanded: &HashSet<String>,
    return_pulses: &HashMap<String, f64>,
    task_return_pulses: &HashMap<String, f64>,
) -> Option<LiveOrgChartAction> {
    let (canvas, _) = ui.allocate_exact_size(chart.size, egui::Sense::hover());
    let origin = canvas.min.to_vec2();
    let palette = Palette::of(ui);
    let now = motion_allowed(ui.ctx()).then(|| ui.input(|input| input.time));
    let mut animate = false;
    // Paint every connection and pulse before drawing any card. Curves can pass
    // behind earlier rows, and a scrolled chart moves every layer together.
    for (index, (role, geometry)) in org.roles.iter().zip(&chart.roles).enumerate() {
        animate |= paint_connection(
            ui.painter(),
            manager_connection(chart, index, orientation),
            origin,
            Stroke::new(1.5, palette.line),
            connection_pulses(
                now,
                return_pulses.get(&role.member_id).copied(),
                working_pulse_color(&role.status, palette),
                palette.online,
                index,
            ),
        );
        for (task_index, &card) in geometry.task_cards.iter().enumerate() {
            let task = role.tasks.get(task_index);
            animate |= paint_connection(
                ui.painter(),
                task_connection(geometry.header, card, orientation),
                origin,
                Stroke::new(1., palette.line),
                connection_pulses(
                    now,
                    task.and_then(|task| task_return_pulses.get(&task.task_id).copied()),
                    task.and_then(|task| working_pulse_color(&task.status, palette)),
                    palette.online,
                    task_index,
                ),
            );
        }
    }
    if animate {
        ui.ctx().request_repaint();
    }

    let mut action = None;
    let manager = chart.manager.translate(origin);
    if ui.is_rect_visible(manager) {
        action = paint_manager(ui, manager, org, language);
    }
    for (role, geometry) in org.roles.iter().zip(&chart.roles) {
        if let Some(clicked) = paint_live_role(
            ui,
            origin,
            geometry,
            role,
            language,
            expanded.contains(&role.member_id),
        ) {
            action = Some(clicked);
        }
    }
    action
}

pub(super) fn render_live_org_chart(
    ui: &mut Ui,
    org: &LiveTeamOrg,
    language: Language,
    orientation: OrgChartOrientation,
    expanded: &HashSet<String>,
    return_pulses: &HashMap<String, f64>,
    task_return_pulses: &HashMap<String, f64>,
) -> Option<LiveOrgChartAction> {
    let toggle =
        orientation_switcher(ui, language, orientation).map(LiveOrgChartAction::SetOrientation);
    let width = ui.available_width().max(1.);
    let chart = match orientation {
        OrgChartOrientation::Horizontal => horizontal_geometry(width, &org.roles, expanded),
        OrgChartOrientation::Vertical => vertical_geometry(width, &org.roles, expanded),
    };
    let paint = |ui: &mut Ui| {
        paint_chart_canvas(
            ui,
            org,
            language,
            orientation,
            &chart,
            expanded,
            return_pulses,
            task_return_pulses,
        )
    };
    let clicked = if chart.size.x > width {
        ui.scope(|ui| {
            thin_team_scroll_style(ui);
            // Leave vertical wheel input available to the containing pane.
            ui.style_mut().always_scroll_the_only_direction = false;
            egui::ScrollArea::horizontal()
                .id_salt("live team org vertical chart")
                .min_scrolled_width(0.)
                .scroll_source(SCROLL_SOURCE)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let action = paint(ui);
                    ui.add_space(THIN_SCROLL_CLEARANCE);
                    action
                })
                .inner
        })
        .inner
    } else {
        paint(ui)
    };
    if org.roles.is_empty() {
        ui.add_space(18.);
        centered(ui, 480., |ui| {
            ui.label(
                RichText::new(language.text("需求定型并派发后，执行角色与任务将在此动态出现"))
                    .size(12.)
                    .color(Palette::of(ui).muted),
            );
        });
    }
    toggle.or(clicked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_preview_limit_is_three() {
        assert_eq!(TASK_PREVIEW_LIMIT, 3);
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
        let plain_content =
            CARD_PAD_Y + HEADER_INTERACT_H + HEADER_ITEM_SPACING_Y + HEADER_INTERACT_H;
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
        assert!(
            expanded > collapsed,
            "展开后列必须更高：{expanded} <= {collapsed}"
        );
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
    fn bezier_samples_are_equidistant_and_reverse_on_the_same_path() {
        let curve = sideways_curve(egui::pos2(0., 0.), egui::pos2(65., 100.));
        let forward = curve.polyline();
        let reversed = CubicBezier([curve.0[3], curve.0[2], curve.0[1], curve.0[0]]).polyline();
        assert_eq!(curve.eval(0.), curve.0[0]);
        assert_eq!(curve.eval(1.), curve.0[3]);
        assert_eq!(sample_arc_length(&forward, 0.), curve.0[0]);
        assert_eq!(sample_arc_length(&forward, 1.), curve.0[3]);
        let mut previous = curve.0[0];
        let length: f32 = forward
            .windows(2)
            .map(|segment| segment[0].distance(segment[1]))
            .sum();
        for step in 1..=20 {
            let fraction = step as f32 / 20.;
            let point = sample_arc_length(&forward, fraction);
            assert!(point.distance(sample_arc_length(&reversed, 1. - fraction)) < 0.001);
            assert!((previous.distance(point) - length / 20.).abs() < 0.15);
            previous = point;
        }
        assert_eq!(sample_arc_length(&[curve.0[0]; 49], 0.5), curve.0[0]);
    }

    #[test]
    fn report_pulse_starts_at_the_child_and_expires_after_2_2_seconds() {
        let deadline = ORG_RETURN_PULSE_SECS;
        assert_eq!(org_return_pulse_phase(0., deadline), Some(1.));
        assert_eq!(org_return_pulse_phase(deadline * 0.25, deadline), Some(0.5));
        assert_eq!(org_return_pulse_phase(deadline * 0.5, deadline), Some(1.));
        assert_eq!(org_return_pulse_phase(deadline, deadline), None);
    }

    #[test]
    fn horizontal_chart_wraps_five_roles_into_centered_rows() {
        let mut roles = vec![role_with_tasks(5); 5];
        roles[1].member_id = "expanded".into();
        let expanded = HashSet::from(["expanded".into()]);
        let chart = horizontal_geometry(750., &roles, &expanded);
        let headers: Vec<_> = chart.roles.iter().map(|role| role.header).collect();
        assert_eq!(chart.manager.center().x, 375.);
        assert_eq!(headers[0].top(), headers[2].top());
        assert_eq!(headers[3].top(), headers[4].top());
        assert_eq!((headers[3].left() + headers[4].right()) * 0.5, 375.);
        assert!(headers[3].top() > chart.roles[1].toggle.unwrap().bottom());
        for (index, role) in chart.roles.iter().enumerate() {
            assert!(Rect::from_min_size(egui::Pos2::ZERO, chart.size).contains_rect(role.header));
            assert!(
                role.task_cards
                    .iter()
                    .all(|card| card.left() >= role.header.left()
                        && card.right() <= role.header.right()
                        && card.top() >= role.header.bottom())
            );
            for other in &headers[index + 1..] {
                assert!(!role.header.intersects(*other));
            }
            let curve = manager_connection(&chart, index, OrgChartOrientation::Horizontal);
            assert_eq!(curve.0[0], chart.manager.center_bottom());
            assert_eq!(curve.0[3], role.header.center_top());
            if index >= 3 {
                let crossing = curve
                    .polyline()
                    .into_iter()
                    .min_by(|a, b| {
                        (a.y - headers[0].center().y)
                            .abs()
                            .total_cmp(&(b.y - headers[0].center().y).abs())
                    })
                    .unwrap();
                assert!(!headers[..3].iter().any(|header| header.contains(crossing)));
            }
        }
        let narrow = horizontal_geometry(160., &roles, &expanded);
        assert_eq!(narrow.size.x, 160.);
        assert!(
            narrow
                .roles
                .windows(2)
                .all(|pair| pair[0].header.bottom() < pair[1].header.top())
        );
        let wider = horizontal_geometry(1000., &roles, &expanded);
        assert_eq!(wider.roles[0].header.top(), wider.roles[2].header.top());
        assert!(wider.roles[2].header.top() < wider.roles[3].header.top());
        assert_eq!(wider.roles[3].header.top(), wider.roles[4].header.top());
    }

    #[test]
    fn vertical_chart_preserves_three_columns_and_expanded_row_clearance() {
        let mut roles = vec![role_with_tasks(0), role_with_tasks(8), role_with_tasks(3)];
        roles[1].member_id = "expanded".into();
        let collapsed = vertical_geometry(250., &roles, &HashSet::new());
        let chart = vertical_geometry(250., &roles, &HashSet::from(["expanded".into()]));
        assert!(chart.size.x > 250.);
        assert!(chart.manager.left() < chart.roles[0].header.left());
        assert_eq!(chart.roles[0].task_cards.len(), 1);
        assert_eq!(collapsed.roles[1].task_cards.len(), 3);
        assert_eq!(chart.roles[1].task_cards.len(), 8);
        assert_eq!(
            chart.roles[2].header.top() - collapsed.roles[2].header.top(),
            5. * (TASK_CARD_H + TASK_CARD_GAP)
        );
        for (index, role) in chart.roles.iter().enumerate() {
            let task = role.task_cards[0];
            assert_eq!(role.header.top(), task.top());
            assert!(role.header.right() < task.left());
            assert!(task.right() <= chart.size.x);
            let curve = manager_connection(&chart, index, OrgChartOrientation::Vertical);
            assert_eq!(curve.0[3], role.header.left_center());
            assert_eq!(
                if index == 0 {
                    curve.0[0].x
                } else {
                    curve.0[0].y
                },
                if index == 0 {
                    chart.manager.right()
                } else {
                    chart.manager.bottom()
                }
            );
            let curve = task_connection(role.header, task, OrgChartOrientation::Vertical);
            assert_eq!(curve.0[0], role.header.right_center());
            assert_eq!(curve.0[3], task.left_center());
        }
        assert!(chart.roles[1].toggle.unwrap().bottom() < chart.roles[2].header.top());
    }
}
