//! Real-time team organisation chart for the `团队架构` sub-tab.
//!
//! Visual language is inherited from `teams.rs::render_org_chart`: a centred
//! Master node, an orthogonal trunk/rail, and a single horizontally-scrollable
//! row of peer cards. Unlike the team editor preview, these cards are live:
//! they show task previews, dependency hints and attention states.

use super::team_workspace::{org_status_kind, status_color};
use super::teams::{
    ORG_GAP_X, ORG_MANAGER_H, ORG_MANAGER_W, ORG_TRUNK, org_node_frame, status_pill,
};
use super::*;
use crate::orchestration::{LiveOrgRole, LiveOrgTask, LiveTeamOrg};
use std::collections::HashSet;

const LIVE_ROLE_MIN_W: f32 = 220.;
const LIVE_ROLE_MAX_W: f32 = 248.;
const TASK_PREVIEW_LIMIT: usize = 3;

// Vertical metrics mirrored from `org_node_frame` and the widgets painted
// inside a role card. `role_card_height` uses these to grow the card on demand
// instead of clipping expanded task rows.
const CARD_PAD_Y: f32 = 16.; // org_node_frame shrink2(vec2(10., 8.))
const CARD_GAP_Y: f32 = 2.; // org_node_frame item_spacing.y
const HEADER_H: f32 = 16.;
const STATUS_H: f32 = 15.;
const BADGE_H: f32 = 20.;
const SEPARATOR_H: f32 = 3.;
const TASK_ROW_H: f32 = 22.;
const EMPTY_H: f32 = 14.;
const TOGGLE_H: f32 = 22.;

fn has_badges(role: &LiveOrgRole) -> bool {
    role.worktree_branch
        .as_deref()
        .is_some_and(|branch| !branch.is_empty())
        || role.rework_count > 0
}

/// Exact height a role card needs for its current rows. Used both for the card
/// itself and for the shared rail row height, so expanding one role never
/// clips its tasks or its "收起" button.
pub(super) fn role_card_height(role: &LiveOrgRole, expanded: bool) -> f32 {
    let visible_tasks = if expanded {
        role.tasks.len()
    } else {
        role.tasks.len().min(TASK_PREVIEW_LIMIT).max(1)
    };
    let task_h = if role.tasks.is_empty() {
        EMPTY_H
    } else {
        visible_tasks as f32 * TASK_ROW_H
    };
    let badge_h = if has_badges(role) { BADGE_H } else { 0. };
    let toggle_h = if role.tasks.len() > TASK_PREVIEW_LIMIT {
        TOGGLE_H
    } else {
        0.
    };
    // header, status, [badge], separator, task block, [toggle]
    let widgets = 4 + usize::from(has_badges(role)) + usize::from(toggle_h > 0.);
    let gaps = (widgets - 1) as f32 * CARD_GAP_Y;
    CARD_PAD_Y + HEADER_H + STATUS_H + badge_h + SEPARATOR_H + task_h + toggle_h + gaps
}

/// What a click on the live chart should do. The caller owns all state changes.
pub(super) enum LiveOrgChartAction {
    Manager,
    Role {
        dispatch_id: Option<String>,
        member_id: String,
        name: String,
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

fn task_status_label(language: Language, status: &str) -> &'static str {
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

/// Paint one live task row. Returns true when the row itself was clicked.
fn paint_task_row(ui: &mut Ui, task: &LiveOrgTask, language: Language, palette: Palette) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width().max(1.), TASK_ROW_H),
        egui::Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        let kind = org_status_kind(&task.status, false);
        let dot = status_color(kind, palette);
        ui.painter()
            .circle_filled(egui::pos2(rect.left() + 5., rect.center().y), 3., dot);
        let mut x = rect.left() + 13.;
        let label_galley = ui.painter().layout_no_wrap(
            task_status_label(language, &task.status).to_owned(),
            FontId::proportional(9.5),
            dot,
        );
        let label_width = label_galley.size().x;
        let label_pos = egui::pos2(x, rect.center().y - label_galley.size().y * 0.5);
        ui.painter().galley(label_pos, label_galley, dot);
        x += label_width + 6.;

        // waiting_deps keeps a short, clipped inline dependency hint so the
        // reason for the wait is legible without overflowing the card.
        let hint = (task.status == "waiting_deps" && !task.deps_titles.is_empty())
            .then(|| format!("{}: {}", language.text("等待"), task.deps_titles.join("、")));
        let hint_galley = hint.as_deref().map(|text| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), FontId::proportional(9.), palette.muted)
        });
        let hint_w = hint_galley
            .as_ref()
            .map(|galley| galley.size().x.min((rect.width() * 0.55).max(24.)))
            .unwrap_or(0.);
        let gap = if hint.is_some() { 6. } else { 0. };
        let title_end = (rect.right() - 4. - hint_w - gap).max(x + 1.);

        let title_galley = ui.painter().layout_no_wrap(
            task.title.clone(),
            FontId::proportional(10.5),
            palette.ink,
        );
        let title_pos = egui::pos2(x, rect.center().y - title_galley.size().y * 0.5);
        let title_clip = egui::Rect::from_x_y_ranges(x..=title_end, rect.y_range())
            .intersect(ui.clip_rect());
        ui.painter().with_clip_rect(title_clip).galley(
            title_pos,
            title_galley,
            if response.hovered() { palette.accent } else { palette.ink },
        );
        if let Some(galley) = hint_galley {
            let hint_x = rect.right() - hint_w - 2.;
            let hint_pos = egui::pos2(hint_x, rect.center().y - galley.size().y * 0.5);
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
    response.on_hover_text(hover).clicked()
}

fn paint_live_role(
    ui: &mut Ui,
    rect: Rect,
    role: &LiveOrgRole,
    language: Language,
    expanded: bool,
) -> Option<LiveOrgChartAction> {
    let palette = Palette::of(ui);
    let kind = org_status_kind(&role.status, role.needs_attention);
    let color = status_color(kind, palette);
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("live org role", &role.member_id)),
        egui::Sense::click(),
    );
    let attention = role.needs_attention || role.status == "failed";
    let mut action = None;
    org_node_frame(ui, rect, false, response.hovered() || attention, |ui| {
        // Header: provider logo, role name, status dot + label.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(5., 0.);
            let (logo_rect, _) = ui.allocate_exact_size(vec2(14., 14.), egui::Sense::hover());
            paint_provider_logo(ui, role.provider, logo_rect);
            ui.add(
                Label::new(RichText::new(&role.name).size(12.5).strong().color(palette.ink))
                    .truncate(),
            )
            .on_hover_text(role.name.clone());
        });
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
        // Lightweight branch / rework badges — only when there is something to
        // show, so cards without badges do not waste a blank row.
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
        ui.separator();

        let limit = if expanded { role.tasks.len() } else { role.tasks.len().min(TASK_PREVIEW_LIMIT) };
        let mut task_clicked = false;
        for task in role.tasks.iter().take(limit) {
            task_clicked |= paint_task_row(ui, task, language, palette);
        }
        if role.tasks.is_empty() {
            ui.label(
                RichText::new(language.text("等待任务派发"))
                    .size(10.5)
                    .color(palette.muted),
            );
        }
        let mut toggle_clicked = false;
        if role.tasks.len() > TASK_PREVIEW_LIMIT {
            let label = if expanded {
                language.text("收起").to_owned()
            } else {
                language.format("查看更多 (+{count})", &[("count", &(role.tasks.len() - TASK_PREVIEW_LIMIT).to_string())])
            };
            if ui
                .add(Button::new(RichText::new(label).size(10.5).color(palette.accent)).frame(false))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                toggle_clicked = true;
            }
        }
        if toggle_clicked {
            action = Some(LiveOrgChartAction::ToggleExpand(role.member_id.clone()));
        } else if task_clicked || response.clicked() {
            action = Some(LiveOrgChartAction::Role {
                dispatch_id: role.dispatch_id.clone(),
                member_id: role.member_id.clone(),
                name: role.name.clone(),
            });
        }
    });
    action
}

/// Render the full live chart. Returns the first interaction that happened
/// this frame, if any.
pub(super) fn render_live_org_chart(
    ui: &mut Ui,
    org: &LiveTeamOrg,
    language: Language,
    expanded: &HashSet<String>,
) -> Option<LiveOrgChartAction> {
    let palette = Palette::of(ui);
    let width = ui.available_width().max(1.);
    let (manager_row, _) = ui.allocate_exact_size(vec2(width, ORG_MANAGER_H), egui::Sense::hover());
    let manager_rect = Rect::from_center_size(
        manager_row.center(),
        vec2(ORG_MANAGER_W.min(width), ORG_MANAGER_H),
    );
    let manager_response = ui.interact(
        manager_rect,
        ui.make_persistent_id("live org manager"),
        egui::Sense::click(),
    );
    let manager_kind = org_status_kind(&org.manager.status, false);
    let manager_color = status_color(manager_kind, palette);
    org_node_frame(ui, manager_rect, true, manager_response.hovered(), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(6., 0.);
            let (logo_rect, _) = ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
            paint_provider_logo(ui, org.manager.provider, logo_rect);
            ui.add(
                Label::new(
                    RichText::new(&org.manager.name)
                        .size(13.5)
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
                    .size(11.)
                    .color(palette.muted),
            )
            .truncate(),
        );
        ui.add(
            Label::new(RichText::new(&org.team_name).size(10.5).color(palette.muted)).truncate(),
        );
    });
    let mut action = manager_response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(language.text("点击跳转到主管会话"))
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
    let max_card_h = org
        .roles
        .iter()
        .map(|role| role_card_height(role, expanded.contains(&role.member_id)))
        .fold(0.0_f32, f32::max);
    let stroke = Stroke::new(1.5, palette.line);
    let rail_y = ui.available_rect_before_wrap().top() + ORG_TRUNK / 2.;
    ui.painter().line_segment(
        [
            manager_rect.center_bottom(),
            egui::pos2(manager_rect.center().x, rail_y),
        ],
        stroke,
    );

    let peer_action = egui::ScrollArea::horizontal()
        .id_salt("live team org roles")
        .scroll_source(SCROLL_SOURCE)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let (row, _) = ui.allocate_exact_size(
                vec2(row_width.max(width), ORG_TRUNK + max_card_h),
                egui::Sense::hover(),
            );
            let first_center_x = row.center().x - (row_width - node_w) * 0.5;
            let last_center_x = first_center_x + row_width - node_w;
            ui.painter().hline(first_center_x..=last_center_x, rail_y, stroke);
            let mut clicked = None;
            for (column, role) in org.roles.iter().enumerate() {
                let x = first_center_x + column as f32 * (node_w + ORG_GAP_X);
                let is_expanded = expanded.contains(&role.member_id);
                let card_h = role_card_height(role, is_expanded);
                let rect = Rect::from_min_size(
                    egui::pos2(x - node_w * 0.5, row.top() + ORG_TRUNK),
                    vec2(node_w, card_h),
                );
                ui.painter().vline(x, rail_y..=rect.top(), stroke);
                if ui.is_rect_visible(rect) {
                    if let Some(node_action) = paint_live_role(ui, rect, role, language, is_expanded) {
                        clicked = Some(node_action);
                    }
                }
            }
            clicked
        })
        .inner;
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
    fn role_card_height_grows_for_expanded_tasks() {
        let tasks: Vec<LiveOrgTask> = (0..5)
            .map(|index| LiveOrgTask {
                task_id: format!("t{index}"),
                title: format!("任务 {index}"),
                status: "waiting_deps".into(),
                deps_titles: vec!["Design".into(), "API".into()],
                result_summary: None,
                rework_count: 0,
            })
            .collect();
        let role = LiveOrgRole {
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
        };

        let collapsed = role_card_height(&role, false);
        let expanded = role_card_height(&role, true);
        assert!(expanded > collapsed, "展开后卡片必须更高：{expanded} <= {collapsed}");
        assert!(
            expanded >= 5. * TASK_ROW_H + TOGGLE_H,
            "必须容纳 5 条任务与收起按钮：{expanded}"
        );
        let minimum_with_chrome = CARD_PAD_Y
            + HEADER_H
            + STATUS_H
            + SEPARATOR_H
            + 5. * TASK_ROW_H
            + TOGGLE_H
            + 4. * CARD_GAP_Y;
        assert!(expanded >= minimum_with_chrome);

        // A badge row adds its own height; cards without badges stay compact.
        let mut with_badge = role.clone();
        with_badge.rework_count = 2;
        assert!(role_card_height(&with_badge, false) > collapsed);
        assert!(!has_badges(&role));
        assert!(has_badges(&with_badge));
    }
}
