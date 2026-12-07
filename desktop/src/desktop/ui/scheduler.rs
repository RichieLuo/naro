//! Full-page Naro scheduled tasks view. Matches the Settings page layout
//! (left task sidebar + centered card-based detail/editor panel).

use super::{
    COLUMN, Icon, Language, ModelCatalogCache, ModelCatalogScope, ModelSelection, Palette,
    Provider, SCROLL_SOURCE, WINDOW_BUTTONS_INSET, WindowHeader, centered, input,
    model_picker::{ModelPicker, ModelPickerChange, ModelPickerMode},
    settings::{
        settings_card, settings_danger_button, settings_divider, settings_input,
        settings_primary_button, settings_row, settings_section, settings_segmented,
        settings_sidebar_width, settings_toggle,
    },
    solid, surface, window_drag_area, window_header,
};
use crate::{
    engine::ModelCatalog,
    routing::{RoutingGroup, SessionRoutingMode},
    scheduler::{self, ScheduleRule, ScheduleRunRecord, ScheduleRunStatus},
};
use chrono::{Local, TimeZone};
use eframe::egui::{
    self, Align, Atom, Button, Color32, FontId, Label, Layout, Margin, RichText, Stroke,
    StrokeKind, TextEdit, Ui, vec2,
};

pub(in crate::desktop) struct ScheduledTask {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub provider: Provider,
    pub selection: ModelSelection,
    pub permission_mode: Option<String>,
    pub routing_mode: SessionRoutingMode,
    pub routing_group_id: Option<String>,
    pub folder: String,
    pub conversation_id: Option<String>,
    pub prompt: String,
    pub rule: ScheduleRule,
    pub next_run_at: u64,
    pub enabled: bool,
    pub last_run: Option<ScheduleRunRecord>,
    pub recent_runs: Vec<ScheduleRunRecord>,
}

pub(in crate::desktop) struct ProjectOption {
    pub name: String,
    pub root_path: String,
}

pub(in crate::desktop) struct ConversationOption {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub provider: Provider,
}

pub(in crate::desktop) struct ScheduledTaskDraft {
    pub name: String,
    pub provider: Provider,
    pub selection: ModelSelection,
    pub permission_mode: Option<String>,
    pub routing_mode: SessionRoutingMode,
    pub routing_group_id: Option<String>,
    pub folder: String,
    pub conversation_id: Option<String>,
    pub prompt: String,
    pub rule: ScheduleRule,
    pub enabled: bool,
}

pub(in crate::desktop) enum SchedulerAction {
    Back,
    Create(ScheduledTaskDraft),
    Update {
        id: String,
        draft: ScheduledTaskDraft,
    },
    SetEnabled {
        id: String,
        enabled: bool,
    },
    RunNow {
        id: String,
    },
    Delete {
        id: String,
    },
    OpenConversation {
        conversation_id: String,
    },
    ChooseFolder,
    RefreshModels,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RuleKind {
    Daily,
    Weekly,
    Cron,
    Interval,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConversationTargetMode {
    NewEachRun,
    ReuseConversation,
}

#[derive(Clone)]
struct TaskForm {
    name: String,
    provider: Provider,
    selection: ModelSelection,
    permission_mode: Option<String>,
    routing_mode: SessionRoutingMode,
    routing_group_id: Option<String>,
    folder: String,
    conversation_mode: ConversationTargetMode,
    conversation_id: Option<String>,
    prompt: String,
    rule_kind: RuleKind,
    hour: u8,
    minute: u8,
    weekdays: [bool; 7],
    cron_expression: String,
    interval_minutes: String,
    enabled: bool,
}

impl Default for TaskForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            provider: Provider::Codex,
            selection: ModelSelection::default(),
            permission_mode: None,
            routing_mode: SessionRoutingMode::Inherit,
            routing_group_id: None,
            folder: String::new(),
            conversation_mode: ConversationTargetMode::NewEachRun,
            conversation_id: None,
            prompt: String::new(),
            rule_kind: RuleKind::Daily,
            hour: 9,
            minute: 0,
            weekdays: [true, true, true, true, true, false, false],
            cron_expression: "0 9 * * 1-5".into(),
            interval_minutes: "60".into(),
            enabled: true,
        }
    }
}

impl TaskForm {
    fn from_task(task: &ScheduledTask) -> Self {
        let mut form = Self {
            name: task.name.clone(),
            provider: task.provider,
            selection: task.selection.clone(),
            permission_mode: task.permission_mode.clone(),
            routing_mode: task.routing_mode,
            routing_group_id: task.routing_group_id.clone(),
            folder: task.folder.clone(),
            conversation_mode: if task.conversation_id.is_some() {
                ConversationTargetMode::ReuseConversation
            } else {
                ConversationTargetMode::NewEachRun
            },
            conversation_id: task.conversation_id.clone(),
            prompt: task.prompt.clone(),
            enabled: task.enabled,
            ..Default::default()
        };
        match &task.rule {
            ScheduleRule::Daily { hour, minute } => {
                form.rule_kind = RuleKind::Daily;
                form.hour = *hour;
                form.minute = *minute;
            }
            ScheduleRule::Weekly { days, hour, minute } => {
                form.rule_kind = RuleKind::Weekly;
                form.hour = *hour;
                form.minute = *minute;
                form.weekdays = [false; 7];
                for &d in days {
                    if (1..=7).contains(&d) {
                        form.weekdays[(d - 1) as usize] = true;
                    }
                }
            }
            ScheduleRule::Cron { expression } => {
                form.rule_kind = RuleKind::Cron;
                form.cron_expression = expression.clone();
            }
            ScheduleRule::Interval { minutes } => {
                form.rule_kind = RuleKind::Interval;
                form.interval_minutes = minutes.to_string();
            }
        }
        form
    }

    fn build_rule(&self) -> Result<ScheduleRule, String> {
        match self.rule_kind {
            RuleKind::Daily => Ok(ScheduleRule::Daily {
                hour: self.hour,
                minute: self.minute,
            }),
            RuleKind::Weekly => {
                let days: Vec<u8> = self
                    .weekdays
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &on)| on.then_some((i + 1) as u8))
                    .collect();
                if days.is_empty() {
                    return Err("请至少选择一个星期几".into());
                }
                Ok(ScheduleRule::Weekly {
                    days,
                    hour: self.hour,
                    minute: self.minute,
                })
            }
            RuleKind::Cron => {
                let expr = self.cron_expression.trim().to_owned();
                scheduler::parse_cron(&expr)?;
                Ok(ScheduleRule::Cron { expression: expr })
            }
            RuleKind::Interval => {
                let minutes = self
                    .interval_minutes
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|&v| v > 0)
                    .ok_or_else(|| "请输入大于 0 的整数分钟".to_owned())?;
                Ok(ScheduleRule::Interval { minutes })
            }
        }
    }

    fn to_draft(&self) -> Result<ScheduledTaskDraft, String> {
        if self.folder.trim().is_empty() {
            return Err("请选择工作目录".into());
        }
        if self.prompt.trim().is_empty() {
            return Err("提示词不能为空".into());
        }
        if self.routing_mode == SessionRoutingMode::Group && self.routing_group_id.is_none() {
            return Err("请选择路由组".into());
        }
        let conversation_id = match self.conversation_mode {
            ConversationTargetMode::NewEachRun => None,
            ConversationTargetMode::ReuseConversation => {
                let id = self
                    .conversation_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "请选择要复用的会话".to_owned())?;
                Some(id.to_owned())
            }
        };
        let rule = self.build_rule()?;
        Ok(ScheduledTaskDraft {
            name: self.name.trim().to_owned(),
            provider: self.provider,
            selection: self.selection.clone(),
            permission_mode: self.permission_mode.clone(),
            routing_mode: self.routing_mode,
            routing_group_id: if self.routing_mode == SessionRoutingMode::Group {
                self.routing_group_id.clone()
            } else {
                None
            },
            folder: self.folder.trim().to_owned(),
            conversation_id,
            prompt: self.prompt.clone(),
            rule,
            enabled: self.enabled,
        })
    }

    fn matches_task(&self, task: &ScheduledTask) -> bool {
        let Ok(rule) = self.build_rule() else {
            return false;
        };
        let target_conv = match self.conversation_mode {
            ConversationTargetMode::NewEachRun => None,
            ConversationTargetMode::ReuseConversation => self.conversation_id.as_deref(),
        };
        let target_group = if self.routing_mode == SessionRoutingMode::Group {
            self.routing_group_id.as_deref()
        } else {
            None
        };
        self.name.trim() == task.name.trim()
            && self.provider == task.provider
            && self.selection.model == task.selection.model
            && self.selection.reasoning_effort == task.selection.reasoning_effort
            && self.selection.fast_mode == task.selection.fast_mode
            && self.permission_mode == task.permission_mode
            && self.routing_mode == task.routing_mode
            && target_group == task.routing_group_id.as_deref()
            && self.folder.trim() == task.folder.trim()
            && target_conv == task.conversation_id.as_deref()
            && self.prompt == task.prompt
            && rule == task.rule
    }

    fn apply_model_change(&mut self, change: ModelPickerChange) {
        match change {
            ModelPickerChange::Provider(provider) => {
                self.provider = provider;
                self.selection = ModelSelection::default();
                self.permission_mode = None;
            }
            ModelPickerChange::Model {
                id,
                retained_effort,
            } => {
                if id != self.selection.model {
                    self.selection.reasoning_effort = retained_effort;
                    self.selection.fast_mode = None;
                }
                self.selection.model = id;
            }
            ModelPickerChange::Effort { model, effort } => {
                self.selection.model = Some(model);
                self.selection.reasoning_effort = effort;
            }
            ModelPickerChange::Speed { model, fast } => {
                self.selection.model = Some(model);
                self.selection.fast_mode = Some(fast);
            }
        }
    }
}

pub(in crate::desktop) struct SchedulerState {
    pub open: bool,
    selected_id: Option<String>,
    creating: bool,
    loaded_task_id: Option<String>,
    form: TaskForm,
    pub error: Option<String>,
    pub notice: Option<String>,
    confirm_delete: Option<String>,
    show_history: bool,
}

impl Default for SchedulerState {
    fn default() -> Self {
        Self {
            open: false,
            selected_id: None,
            creating: false,
            loaded_task_id: None,
            form: TaskForm::default(),
            error: None,
            notice: None,
            confirm_delete: None,
            show_history: false,
        }
    }
}

impl SchedulerState {
    pub fn provider(&self) -> Provider {
        self.form.provider
    }

    pub fn set_folder(&mut self, path: String) {
        if self.form.folder != path {
            self.form.folder = path;
            self.form.conversation_id = None;
        }
    }

    pub fn begin_create(&mut self, default_provider: Provider, default_folder: String) {
        self.creating = true;
        self.selected_id = None;
        self.loaded_task_id = None;
        self.confirm_delete = None;
        self.error = None;
        self.notice = None;
        self.form = TaskForm {
            provider: default_provider,
            folder: default_folder,
            ..Default::default()
        };
    }

    pub fn on_created(&mut self, new_id: String) {
        self.creating = false;
        self.selected_id = Some(new_id);
        self.loaded_task_id = None;
        self.error = None;
        self.notice = Some("已创建定时任务".into());
    }

    pub fn on_updated(&mut self) {
        self.loaded_task_id = None;
        self.error = None;
        self.notice = Some("已保存修改".into());
    }

    pub fn on_run_now(&mut self) {
        self.error = None;
        self.notice = Some("已触发立即执行".into());
    }

    pub fn on_deleted(&mut self, deleted_id: &str) {
        if self.selected_id.as_deref() == Some(deleted_id) {
            self.selected_id = None;
            self.loaded_task_id = None;
        }
        self.confirm_delete = None;
        self.error = None;
        self.notice = Some("已删除定时任务".into());
    }

    fn sync_selection(&mut self, tasks: &[ScheduledTask]) {
        if self.creating {
            return;
        }
        if let Some(id) = &self.selected_id
            && !tasks.iter().any(|t| &t.id == id)
        {
            self.selected_id = None;
            self.loaded_task_id = None;
        }
        if self.selected_id.is_none()
            && let Some(first) = tasks.first()
        {
            self.selected_id = Some(first.id.clone());
        }
        if let Some(id) = &self.selected_id
            && self.loaded_task_id.as_deref() != Some(id.as_str())
            && let Some(task) = tasks.iter().find(|t| &t.id == id)
        {
            self.form = TaskForm::from_task(task);
            self.loaded_task_id = Some(task.id.clone());
            self.confirm_delete = None;
            self.show_history = false;
        }
    }
}

fn tr(language: Language, zh: &'static str, en: &'static str, ja: &'static str) -> &'static str {
    match language {
        Language::Chinese => zh,
        Language::English => en,
        Language::Japanese => ja,
    }
}

pub(in crate::desktop) fn show_scheduler_page(
    ctx: &egui::Context,
    header: &WindowHeader,
    state: &mut SchedulerState,
    tasks: &[ScheduledTask],
    projects: &[ProjectOption],
    conversations: &[ConversationOption],
    model_catalogs: &ModelCatalogCache,
    available_providers: &[Provider],
    routing_groups: &[RoutingGroup],
    default_provider: Provider,
    default_folder: &str,
) -> Vec<SchedulerAction> {
    state.sync_selection(tasks);
    let palette = Palette::from_context(ctx);
    let language = ctx
        .data(|data| data.get_temp::<Language>(egui::Id::new("interface language")))
        .unwrap_or_default();
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let mut actions = Vec::new();
    let enabled_count = tasks.iter().filter(|t| t.enabled).count();

    window_header(
        ctx,
        "scheduler-header",
        WINDOW_BUTTONS_INSET,
        header,
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing = vec2(8., 0.);
            ui.label(
                RichText::new(t("定时任务", "Scheduled Tasks", "定期タスク"))
                    .size(13.5)
                    .strong()
                    .color(palette.ink),
            );
            if !tasks.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "· {} / {} {}",
                        enabled_count,
                        tasks.len(),
                        t("已启用", "enabled", "有効")
                    ))
                    .size(12.)
                    .color(palette.muted),
                );
            }
            window_drag_area(ui, ui.available_rect_before_wrap());
        },
    );

    // Left sidebar: Back + New Task + Task list
    let sidebar_width = settings_sidebar_width(ctx).max(256.);
    egui::SidePanel::left("scheduler-sidebar")
        .exact_width(sidebar_width)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(palette.sidebar)
                .inner_margin(Margin::symmetric(12, 14)),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(8., 5.);
            let width = ui.available_width();

            // Back to conversations
            let back_btn = Button::new((
                Icon::Left.atom(),
                RichText::new(language.text("返回会话"))
                    .size(13.)
                    .color(palette.ink),
                Atom::grow(),
            ))
            .corner_radius(8)
            .min_size(vec2(width, 34.))
            .frame_when_inactive(false)
            .atom_ui(ui);
            Icon::Left.paint_in(
                ui,
                &back_btn,
                if back_btn.response.hovered() {
                    palette.accent
                } else {
                    palette.muted
                },
            );
            if back_btn.response.clicked() {
                actions.push(SchedulerAction::Back);
            }

            ui.add_space(2.);
            let (sep_rect, _) = ui.allocate_exact_size(vec2(width, 1.), egui::Sense::hover());
            ui.painter().hline(
                sep_rect.x_range(),
                sep_rect.center().y,
                Stroke::new(1., palette.line),
            );
            ui.add_space(4.);

            // Primary "+ New scheduled task" button
            if solid(ui, palette.accent_soft, palette.tint, |ui| {
                let button = Button::new((
                    Icon::Plus.atom(),
                    RichText::new(t("新建定时任务", "New scheduled task", "新しい定期タスク"))
                        .size(13.5)
                        .color(palette.ink),
                    Atom::grow(),
                ))
                .corner_radius(8)
                .min_size(vec2(width, 36.))
                .atom_ui(ui);
                Icon::Plus.paint_in(ui, &button, palette.ink);
                button.response
            })
            .clicked()
            {
                let folder = if !default_folder.is_empty() {
                    default_folder.to_owned()
                } else {
                    projects
                        .first()
                        .map(|p| p.root_path.clone())
                        .unwrap_or_default()
                };
                state.begin_create(default_provider, folder);
            }

            ui.add_space(6.);

            // Task list
            egui::ScrollArea::vertical()
                .id_salt("scheduler-task-list")
                .scroll_source(SCROLL_SOURCE)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(6., 4.);
                    if tasks.is_empty() {
                        ui.add_space(16.);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(t(
                                    "暂无定时任务",
                                    "No scheduled tasks",
                                    "定期タスクはありません",
                                ))
                                .size(12.5)
                                .color(palette.muted),
                            );
                        });
                    }
                    for task in tasks {
                        let selected =
                            !state.creating && state.selected_id.as_deref() == Some(task.id.as_str());
                        if task_sidebar_item(ui, task, selected, language).clicked() {
                            state.creating = false;
                            state.selected_id = Some(task.id.clone());
                            state.form = TaskForm::from_task(task);
                            state.loaded_task_id = Some(task.id.clone());
                            state.confirm_delete = None;
                            state.error = None;
                            state.notice = None;
                            state.show_history = false;
                        }
                    }
                });

            let rect = ui.max_rect();
            ui.painter().vline(
                rect.right() + 12. - 0.5,
                ui.ctx().content_rect().y_range(),
                Stroke::new(1., palette.line),
            );
        });

    // Right central panel
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(palette.canvas))
        .show(ctx, |ui| {
            let selected_task = if state.creating {
                None
            } else {
                state
                    .selected_id
                    .as_deref()
                    .and_then(|id| tasks.iter().find(|t| t.id == id))
            };

            if selected_task.is_none() && !state.creating {
                // Clean empty state
                ui.centered_and_justified(|ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(32, 24))
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                let (icon_rect, _) =
                                    ui.allocate_exact_size(vec2(48., 48.), egui::Sense::hover());
                                ui.painter().rect_filled(icon_rect, 12., palette.tint);
                                Icon::Clock.paint(ui.painter(), icon_rect.center(), palette.accent);
                                ui.add_space(14.);
                                ui.label(
                                    RichText::new(t(
                                        "还没有定时任务",
                                        "No scheduled tasks yet",
                                        "定期タスクはまだありません",
                                    ))
                                    .size(18.)
                                    .strong()
                                    .color(palette.ink),
                                );
                                ui.add_space(6.);
                                ui.add(
                                    Label::new(
                                        RichText::new(t(
                                            "设置按每天、每周或 Cron 表达式自动执行的提示词任务，定期巡检代码、汇总进展或执行例行工作。",
                                            "Automate recurring prompts on a daily, weekly, or Cron schedule for code checks, summaries, and routine work.",
                                            "毎日・毎週・Cron 式でプロンプトを自動実行し、定期チェックやレポート作成を行えます。",
                                        ))
                                        .size(13.)
                                        .color(palette.muted),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(18.);
                                if settings_primary_button(
                                    ui,
                                    t("新建定时任务", "New scheduled task", "新しい定期タスク"),
                                )
                                .clicked()
                                {
                                    let folder = if !default_folder.is_empty() {
                                        default_folder.to_owned()
                                    } else {
                                        projects
                                            .first()
                                            .map(|p| p.root_path.clone())
                                            .unwrap_or_default()
                                    };
                                    state.begin_create(default_provider, folder);
                                }
                            });
                        });
                });
                return;
            }

            egui::ScrollArea::vertical()
                .id_salt(("scheduler detail", state.creating, &state.selected_id))
                .scroll_source(SCROLL_SOURCE)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(36, 26))
                        .show(ui, |ui| {
                            centered(ui, COLUMN, |ui| {
                                ui.spacing_mut().item_spacing = vec2(8., 0.);
                                render_detail_body(
                                    ui,
                                    state,
                                    selected_task,
                                    tasks,
                                    projects,
                                    conversations,
                                    model_catalogs,
                                    available_providers,
                                    routing_groups,
                                    language,
                                    &mut actions,
                                );
                            });
                        });
                });
        });

    actions
}

fn task_sidebar_item(
    ui: &mut Ui,
    task: &ScheduledTask,
    selected: bool,
    language: Language,
) -> egui::Response {
    let palette = Palette::of(ui);
    let width = ui.available_width();
    let height = 56.;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    let hovered = response.hovered();
    let (fill, stroke) = if selected {
        (palette.tint, Stroke::new(1., palette.tint_line))
    } else if hovered {
        (palette.soft, Stroke::NONE)
    } else {
        (Color32::TRANSPARENT, Stroke::NONE)
    };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        ui.painter()
            .rect(rect, 8., fill, stroke, StrokeKind::Inside);
    }

    let is_running = task
        .last_run
        .as_ref()
        .is_some_and(|r| r.status == ScheduleRunStatus::Running);
    let last_failed = task
        .last_run
        .as_ref()
        .is_some_and(|r| r.status == ScheduleRunStatus::Failed);
    let dot_color = if is_running {
        palette.accent
    } else if !task.enabled {
        palette.muted
    } else if last_failed {
        palette.danger
    } else {
        palette.online
    };

    let inner = rect.shrink2(vec2(10., 8.));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.set_width(inner.width());
        ui.spacing_mut().item_spacing = vec2(6., 4.);
        ui.horizontal(|ui| {
            let (dot_rect, _) = ui.allocate_exact_size(vec2(8., 16.), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot_rect.center(), 3.5, dot_color);
            ui.add(
                Label::new(
                    RichText::new(&task.display_name)
                        .size(13.)
                        .strong()
                        .color(if selected {
                            palette.accent
                        } else if task.enabled {
                            palette.ink
                        } else {
                            palette.muted
                        }),
                )
                .truncate(),
            );
        });
        let rule_summary = format_rule_summary(language, &task.rule);
        let subtitle = if is_running {
            format!("{} · {}", rule_summary, tr(language, "运行中", "Running", "実行中"))
        } else if !task.enabled {
            format!("{} · {}", rule_summary, tr(language, "已暂停", "Paused", "一時停止"))
        } else {
            rule_summary
        };
        ui.add(
            Label::new(
                RichText::new(subtitle)
                    .size(11.5)
                    .color(if is_running {
                        palette.accent
                    } else {
                        palette.muted
                    }),
            )
            .truncate(),
        );
    });

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[allow(clippy::too_many_arguments)]
fn render_detail_body(
    ui: &mut Ui,
    state: &mut SchedulerState,
    selected_task: Option<&ScheduledTask>,
    tasks: &[ScheduledTask],
    projects: &[ProjectOption],
    conversations: &[ConversationOption],
    model_catalogs: &ModelCatalogCache,
    available_providers: &[Provider],
    routing_groups: &[RoutingGroup],
    language: Language,
    actions: &mut Vec<SchedulerAction>,
) {
    let palette = Palette::of(ui);
    let t = |zh, en, ja| tr(language, zh, en, ja);

    // 1. Page Header
    let is_running = selected_task
        .and_then(|task| task.last_run.as_ref())
        .is_some_and(|r| r.status == ScheduleRunStatus::Running);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(10., 0.);
        let heading_text = if let Some(task) = selected_task {
            task.display_name.clone()
        } else {
            t("新建定时任务", "New scheduled task", "新しい定期タスク").to_owned()
        };
        ui.label(
            RichText::new(heading_text)
                .size(20.)
                .strong()
                .color(palette.ink),
        );
        if let Some(task) = selected_task {
            let (badge_text, badge_bg, badge_fg) = if is_running {
                (t("运行中", "Running", "実行中"), palette.tint, palette.accent)
            } else if task.enabled {
                (
                    t("已启用", "Enabled", "有効"),
                    palette.online_bg,
                    palette.online,
                )
            } else {
                (t("已暂停", "Paused", "一時停止"), palette.soft, palette.muted)
            };
            status_pill(ui, badge_text, badge_bg, badge_fg);
        }

        if let Some(task) = selected_task {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                if state.confirm_delete.as_deref() == Some(task.id.as_str()) {
                    if ui
                        .add(
                            Button::new(
                                RichText::new(t("取消", "Cancel", "キャンセル"))
                                    .size(12.5)
                                    .color(palette.muted),
                            )
                            .corner_radius(7)
                            .min_size(vec2(0., 28.)),
                        )
                        .clicked()
                    {
                        state.confirm_delete = None;
                    }
                    if settings_danger_button(ui, t("确认删除", "Confirm delete", "削除する"))
                        .clicked()
                    {
                        actions.push(SchedulerAction::Delete {
                            id: task.id.clone(),
                        });
                    }
                } else if settings_danger_button(ui, t("删除", "Delete", "削除")).clicked() {
                    state.confirm_delete = Some(task.id.clone());
                }

                ui.add_enabled_ui(!is_running, |ui| {
                    let run_btn = Button::new((
                        Icon::Play.atom(),
                        RichText::new(t("立即执行", "Run now", "今すぐ実行"))
                            .size(12.5)
                            .color(if is_running {
                                palette.muted
                            } else {
                                palette.ink
                            }),
                    ))
                    .corner_radius(7)
                    .min_size(vec2(0., 28.))
                    .atom_ui(ui);
                    Icon::Play.paint_in(
                        ui,
                        &run_btn,
                        if is_running {
                            palette.muted
                        } else {
                            palette.accent
                        },
                    );
                    if run_btn.response.clicked() {
                        actions.push(SchedulerAction::RunNow {
                            id: task.id.clone(),
                        });
                    }
                });

                let mut enabled = task.enabled;
                if settings_toggle(ui, &mut enabled, t("启用任务", "Enable task", "有効化"))
                    .changed()
                {
                    state.form.enabled = enabled;
                    actions.push(SchedulerAction::SetEnabled {
                        id: task.id.clone(),
                        enabled,
                    });
                }
            });
        }
    });
    ui.add_space(14.);

    // 2. Error / Notice Banner
    if let Some(error) = &state.error {
        banner(ui, error, palette.danger_surface, palette.danger);
        ui.add_space(12.);
    } else if let Some(notice) = &state.notice {
        banner(ui, notice, palette.tint, palette.accent);
        ui.add_space(12.);
    }

    // 3. Execution Status & History Card (for existing tasks)
    if let Some(task) = selected_task {
        settings_card(ui, |ui| {
            // Next run row
            settings_row(
                ui,
                t("下次执行", "Next run", "次回実行"),
                None,
                |ui| {
                    let next_text = if task.enabled {
                        format!(
                            "{}  ({})",
                            format_unix_local(task.next_run_at),
                            format_relative_future(language, task.next_run_at)
                        )
                    } else {
                        t("任务已暂停", "Task paused", "一時停止中").to_owned()
                    };
                    ui.label(
                        RichText::new(next_text)
                            .size(13.)
                            .color(if task.enabled {
                                palette.ink
                            } else {
                                palette.muted
                            }),
                    );
                },
            );
            settings_divider(ui);

            // Last run row
            let last_error = task
                .last_run
                .as_ref()
                .and_then(|r| r.error.as_deref());
            settings_row(
                ui,
                t("上次执行", "Last run", "前回実行"),
                last_error,
                |ui| {
                    if let Some(last) = &task.last_run {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8., 0.);
                            if let Some(conv_id) = &last.conversation_id {
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new(t(
                                                "查看会话 →",
                                                "Open session →",
                                                "セッションを開く →",
                                            ))
                                            .size(12.)
                                            .color(palette.accent),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    actions.push(SchedulerAction::OpenConversation {
                                        conversation_id: conv_id.clone(),
                                    });
                                }
                            }
                            ui.label(
                                RichText::new(format_unix_local(last.started_at))
                                    .size(12.5)
                                    .color(palette.muted),
                            );
                            if last.manual {
                                status_pill(
                                    ui,
                                    t("手动", "Manual", "手動"),
                                    palette.soft,
                                    palette.muted,
                                );
                            }
                            let (label, bg, fg) = run_status_badge(language, last.status, palette);
                            status_pill(ui, label, bg, fg);
                        });
                    } else {
                        ui.label(
                            RichText::new(t("尚未执行", "Never run yet", "未実行"))
                                .size(12.5)
                                .color(palette.muted),
                        );
                    }
                },
            );

            // Expandable recent runs
            if task.recent_runs.len() > 1 {
                settings_divider(ui);
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(0, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let toggle_label = if state.show_history {
                            format!(
                                "▾ {} ({})",
                                t("收起执行记录", "Hide history", "履歴を閉じる"),
                                task.recent_runs.len()
                            )
                        } else {
                            format!(
                                "▸ {} ({})",
                                t("最近执行记录", "Recent runs", "最近の実行履歴"),
                                task.recent_runs.len()
                            )
                        };
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(toggle_label)
                                        .size(12.)
                                        .color(palette.muted),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            state.show_history = !state.show_history;
                        }
                        if state.show_history {
                            ui.add_space(6.);
                            for rec in task.recent_runs.iter().take(6) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(8., 4.);
                                    let (label, bg, fg) =
                                        run_status_badge(language, rec.status, palette);
                                    status_pill(ui, label, bg, fg);
                                    ui.label(
                                        RichText::new(format_unix_local(rec.started_at))
                                            .size(12.)
                                            .color(palette.ink),
                                    );
                                    if rec.manual {
                                        ui.label(
                                            RichText::new(t("手动触发", "Manual", "手動"))
                                                .size(11.5)
                                                .color(palette.muted),
                                        );
                                    }
                                    if let Some(err) = &rec.error {
                                        ui.add(
                                            Label::new(
                                                RichText::new(err)
                                                    .size(11.5)
                                                    .color(palette.danger),
                                            )
                                            .truncate(),
                                        );
                                    }
                                    if let Some(conv_id) = &rec.conversation_id {
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        Button::new(
                                                            RichText::new(t(
                                                                "打开会话",
                                                                "Open",
                                                                "開く",
                                                            ))
                                                            .size(11.5)
                                                            .color(palette.accent),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(
                                                        SchedulerAction::OpenConversation {
                                                            conversation_id: conv_id.clone(),
                                                        },
                                                    );
                                                }
                                            },
                                        );
                                    }
                                });
                                ui.add_space(3.);
                            }
                        }
                    });
            }
        });
        ui.add_space(18.);
    }

    // 4. Section: Basic info
    settings_section(
        ui,
        t("基本信息", "General", "基本情報"),
        None,
        |ui| {
            // Task name
            settings_row(
                ui,
                t("任务名称", "Task name", "タスク名"),
                Some(t(
                    "留空时将自动使用提示词首行作为名称。",
                    "Leave blank to use the first line of the prompt.",
                    "空欄の場合はプロンプトの1行目が使われます。",
                )),
                |ui| {
                    let w = (ui.available_width() * 0.54).clamp(180., 300.);
                    ui.allocate_ui_with_layout(
                        vec2(w, 30.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            settings_input(
                                ui,
                                ui.make_persistent_id("scheduler task name"),
                                &mut state.form.name,
                                t("例如：每日代码巡检", "e.g. Daily repo review", "例：毎日のコード確認"),
                            );
                        },
                    );
                },
            );
            settings_divider(ui);

            // Workspace folder (quick project selector + custom folder button)
            let matched_project = projects
                .iter()
                .find(|p| p.root_path == state.form.folder.trim());
            let folder_desc = if state.form.folder.trim().is_empty() {
                t(
                    "选择任务执行时所在的本地项目目录。",
                    "Choose the local project folder where this task runs.",
                    "タスクを実行するローカルプロジェクトフォルダーを選択します。",
                )
                .to_owned()
            } else {
                state.form.folder.clone()
            };
            settings_row(
                ui,
                t("工作目录", "Workspace folder", "作業フォルダー"),
                Some(folder_desc.as_str()),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 0.);
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(t("浏览…", "Browse…", "参照…"))
                                        .size(12.5)
                                        .color(palette.ink),
                                )
                                .corner_radius(7)
                                .min_size(vec2(0., 28.)),
                            )
                            .clicked()
                        {
                            actions.push(SchedulerAction::ChooseFolder);
                        }
                        if !projects.is_empty() {
                            let selected_label = matched_project
                                .map(|p| p.name.as_str())
                                .unwrap_or_else(|| {
                                    if state.form.folder.trim().is_empty() {
                                        t("选择已有项目", "Select project", "プロジェクトを選択")
                                    } else {
                                        t("自定义目录", "Custom folder", "カスタムフォルダー")
                                    }
                                });
                            egui::ComboBox::from_id_salt("scheduler project picker")
                                .width(180.)
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for project in projects {
                                        let is_selected =
                                            state.form.folder.trim() == project.root_path;
                                        if ui
                                            .selectable_label(is_selected, &project.name)
                                            .on_hover_text(&project.root_path)
                                            .clicked()
                                        {
                                            state.set_folder(project.root_path.clone());
                                        }
                                    }
                                });
                        }
                    });
                },
            );
            settings_divider(ui);

            // Conversation mode: New each run vs Reuse conversation
            settings_row(
                ui,
                t("会话方式", "Session mode", "セッション方式"),
                Some(t(
                    "选择每次触发新建独立会话，还是在指定会话中持续追加。",
                    "Start a fresh session each run or continue in a fixed session.",
                    "毎回新しいセッションを作るか、固定のセッションで続けるかを選びます。",
                )),
                |ui| {
                    let options = [
                        (
                            ConversationTargetMode::NewEachRun,
                            t("每次新建", "New session", "毎回新規"),
                        ),
                        (
                            ConversationTargetMode::ReuseConversation,
                            t("固定会话", "Fixed session", "固定セッション"),
                        ),
                    ];
                    settings_segmented(
                        ui,
                        "scheduler conv mode",
                        &mut state.form.conversation_mode,
                        &options,
                    );
                },
            );

            if state.form.conversation_mode == ConversationTargetMode::ReuseConversation {
                settings_divider(ui);
                let folder_trimmed = state.form.folder.trim();
                let matching_convs: Vec<&ConversationOption> = conversations
                    .iter()
                    .filter(|c| folder_trimmed.is_empty() || c.cwd == folder_trimmed)
                    .collect();
                let display_convs: Vec<&ConversationOption> = if matching_convs.is_empty() {
                    conversations.iter().collect()
                } else {
                    matching_convs
                };
                let selected_conv_label = state
                    .form
                    .conversation_id
                    .as_deref()
                    .and_then(|id| {
                        conversations
                            .iter()
                            .find(|c| c.id == id)
                            .map(|c| c.title.clone())
                            .or_else(|| Some(id.to_owned()))
                    })
                    .unwrap_or_else(|| {
                        t("请选择目标会话", "Select a session", "セッションを選択").to_owned()
                    });
                settings_row(
                    ui,
                    t("目标会话", "Target session", "対象セッション"),
                    Some(t(
                        "定时触发时会将提示词发送到该会话中继续对话。",
                        "Scheduled prompts will be sent to this session.",
                        "定期実行時にこのセッションへプロンプトを送信します。",
                    )),
                    |ui| {
                        egui::ComboBox::from_id_salt("scheduler target conv")
                            .width(230.)
                            .selected_text(selected_conv_label)
                            .show_ui(ui, |ui| {
                                if display_convs.is_empty() {
                                    ui.label(
                                        RichText::new(t(
                                            "当前目录下暂无可选会话",
                                            "No sessions available",
                                            "利用可能なセッションがありません",
                                        ))
                                        .size(12.)
                                        .color(palette.muted),
                                    );
                                }
                                for conv in display_convs {
                                    let title = if conv.title.trim().is_empty() {
                                        conv.id.as_str()
                                    } else {
                                        conv.title.as_str()
                                    };
                                    let selected =
                                        state.form.conversation_id.as_deref() == Some(&conv.id);
                                    if ui
                                        .selectable_label(
                                            selected,
                                            format!("{} · {}", conv.provider.label(), title),
                                        )
                                        .clicked()
                                    {
                                        state.form.conversation_id = Some(conv.id.clone());
                                    }
                                }
                            });
                    },
                );
            }
            settings_divider(ui);

            // Prompt multiline editor
            egui::Frame::new()
                .inner_margin(Margin::symmetric(0, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(t("提示词", "Prompt", "プロンプト"))
                            .size(13.5)
                            .color(palette.ink),
                    );
                    ui.add_space(6.);
                    let prompt_id = ui.make_persistent_id("scheduler prompt input");
                    let focused = ui.ctx().memory(|m| m.has_focus(prompt_id));
                    let stroke = if focused {
                        Stroke::new(1.2, palette.accent)
                    } else {
                        Stroke::new(1., palette.line)
                    };
                    egui::Frame::new()
                        .fill(palette.canvas)
                        .stroke(stroke)
                        .corner_radius(8)
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            input::text_edit(
                                ui,
                                TextEdit::multiline(&mut state.form.prompt)
                                    .id(prompt_id)
                                    .font(FontId::proportional(13.))
                                    .desired_rows(4)
                                    .desired_width(f32::INFINITY)
                                    .frame(false)
                                    .hint_text(input::hint_text(t(
                                        "输入每次定时触发时要发送给 Agent 的提示词…",
                                        "Enter the prompt to send on each scheduled run…",
                                        "定期実行時に送信するプロンプトを入力…",
                                    ))),
                                false,
                            );
                        });
                });
        },
    );
    ui.add_space(18.);

    // 5. Section: Schedule rule
    settings_section(
        ui,
        t("调度规则", "Schedule", "スケジュール"),
        None,
        |ui| {
            // Rule kind segmented bar
            settings_row(
                ui,
                t("触发方式", "Frequency", "実行頻度"),
                None,
                |ui| {
                    let show_interval = state.form.rule_kind == RuleKind::Interval
                        || selected_task.is_some_and(|t| matches!(t.rule, ScheduleRule::Interval { .. }));
                    if show_interval {
                        let options = [
                            (RuleKind::Daily, t("每天", "Daily", "毎日")),
                            (RuleKind::Weekly, t("每周", "Weekly", "毎週")),
                            (RuleKind::Cron, "Cron"),
                            (RuleKind::Interval, t("固定间隔", "Interval", "間隔")),
                        ];
                        settings_segmented(
                            ui,
                            "scheduler rule kind",
                            &mut state.form.rule_kind,
                            &options,
                        );
                    } else {
                        let options = [
                            (RuleKind::Daily, t("每天", "Daily", "毎日")),
                            (RuleKind::Weekly, t("每周", "Weekly", "毎週")),
                            (RuleKind::Cron, "Cron"),
                        ];
                        settings_segmented(
                            ui,
                            "scheduler rule kind",
                            &mut state.form.rule_kind,
                            &options,
                        );
                    }
                },
            );
            settings_divider(ui);

            match state.form.rule_kind {
                RuleKind::Daily => {
                    time_picker_row(ui, &mut state.form.hour, &mut state.form.minute, language);
                }
                RuleKind::Weekly => {
                    weekday_picker_row(ui, &mut state.form.weekdays, language);
                    settings_divider(ui);
                    time_picker_row(ui, &mut state.form.hour, &mut state.form.minute, language);
                }
                RuleKind::Cron => {
                    cron_picker_row(ui, &mut state.form.cron_expression, language);
                }
                RuleKind::Interval => {
                    settings_row(
                        ui,
                        t("间隔（分钟）", "Interval (minutes)", "間隔（分）"),
                        Some(t(
                            "请输入大于 0 的整数分钟数。",
                            "Enter a whole number greater than 0.",
                            "1 以上の整数を入力してください。",
                        )),
                        |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(120., 30.),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    settings_input(
                                        ui,
                                        ui.make_persistent_id("scheduler interval input"),
                                        &mut state.form.interval_minutes,
                                        "60",
                                    );
                                },
                            );
                        },
                    );
                }
            }

            // Live preview of next 3 runs
            settings_divider(ui);
            let preview_result = state
                .form
                .build_rule()
                .and_then(|rule| scheduler::next_run_preview(&rule, 3));
            egui::Frame::new()
                .inner_margin(Margin::symmetric(0, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match preview_result {
                        Ok(times) => {
                            let formatted: Vec<String> =
                                times.into_iter().map(format_unix_local_short).collect();
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6., 4.);
                                ui.label(
                                    RichText::new(t(
                                        "接下来触发：",
                                        "Next runs:",
                                        "次回以降の予定：",
                                    ))
                                    .size(12.)
                                    .color(palette.muted),
                                );
                                ui.label(
                                    RichText::new(formatted.join("  ·  "))
                                        .size(12.)
                                        .color(palette.accent),
                                );
                            });
                        }
                        Err(err) => {
                            ui.label(RichText::new(err).size(12.).color(palette.danger));
                        }
                    }
                });
        },
    );
    ui.add_space(18.);

    // 6. Section: Model & Execution settings
    settings_section(
        ui,
        t("模型与执行", "Model & Execution", "モデルと実行"),
        None,
        |ui| {
            // Model picker row
            let entry = model_catalogs.entry(&ModelCatalogScope::Local, state.form.provider);
            let picker = ModelPicker {
                provider: state.form.provider,
                available_providers,
                catalog: entry.and_then(|entry| entry.catalog.as_ref()),
                catalog_entry: entry,
                model: state.form.selection.model.as_deref(),
                reasoning_effort: state.form.selection.reasoning_effort.as_deref(),
                fast_mode: state.form.selection.fast_mode,
                needs_reselect: None,
                mode: ModelPickerMode::ScheduledTask,
            };
            let picked = settings_row(
                ui,
                language.text("模型设置"),
                Some(t(
                    "选择执行此定时任务的引擎、模型与思考强度。",
                    "Choose the engine, model, and reasoning effort for this task.",
                    "このタスクで使用するエンジン・モデル・思考強度を選択します。",
                )),
                |ui| {
                    let width = (ui.available_width() * 0.58).min(310.);
                    ui.allocate_ui_with_layout(
                        vec2(width, 34.),
                        Layout::right_to_left(Align::Center),
                        |ui| picker.show(ui),
                    )
                    .inner
                },
            );
            if let Some(change) = picked.change {
                state.form.apply_model_change(change);
            }
            if picked.refresh {
                actions.push(SchedulerAction::RefreshModels);
            }
            settings_divider(ui);

            // Permission mode row
            let default_label = language.text("默认");
            let catalog = model_catalogs
                .entry(&ModelCatalogScope::Local, state.form.provider)
                .and_then(|entry| entry.catalog.as_ref());
            let perm_label = permission_label(language, catalog, state.form.permission_mode.as_deref())
                .unwrap_or(default_label)
                .to_owned();
            settings_row(
                ui,
                permission_category(language, state.form.provider),
                Some(t(
                    "权限可能允许任务自动修改文件或执行命令，请按需选择。",
                    "Permissions may allow automatic file edits or commands; choose carefully.",
                    "権限によってはファイル変更やコマンド実行が自動許可されます。",
                )),
                |ui| {
                    egui::ComboBox::from_id_salt("scheduler permission")
                        .width(180.)
                        .selected_text(perm_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut state.form.permission_mode, None, default_label);
                            if let Some(catalog) = catalog {
                                for permission in &catalog.permission_modes {
                                    ui.selectable_value(
                                        &mut state.form.permission_mode,
                                        Some(permission.id.clone()),
                                        language.text(&permission.label),
                                    )
                                    .on_hover_text(language.text(&permission.description));
                                }
                            }
                        });
                },
            );
            settings_divider(ui);

            // Routing row
            let route_label = match state.form.routing_mode {
                SessionRoutingMode::Inherit => t("继承全局", "Follow global", "全体設定に従う"),
                SessionRoutingMode::Off => t("关闭", "Off", "オフ"),
                SessionRoutingMode::Group => t("指定路由组", "Specific group", "グループを指定"),
            };
            settings_row(
                ui,
                t("任务路由", "Task routing", "ルーティング"),
                None,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 0.);
                        if state.form.routing_mode == SessionRoutingMode::Group {
                            if state
                                .form
                                .routing_group_id
                                .as_ref()
                                .is_some_and(|id| !routing_groups.iter().any(|g| &g.id == id))
                            {
                                state.form.routing_group_id = None;
                            }
                            let group_label = state
                                .form
                                .routing_group_id
                                .as_ref()
                                .and_then(|id| routing_groups.iter().find(|g| &g.id == id))
                                .map(|g| g.name.as_str())
                                .unwrap_or(t("选择路由组", "Select group", "グループを選択"));
                            egui::ComboBox::from_id_salt("scheduler routing group")
                                .width(150.)
                                .selected_text(group_label)
                                .show_ui(ui, |ui| {
                                    for group in routing_groups {
                                        ui.selectable_value(
                                            &mut state.form.routing_group_id,
                                            Some(group.id.clone()),
                                            &group.name,
                                        );
                                    }
                                });
                        } else {
                            state.form.routing_group_id = None;
                        }
                        egui::ComboBox::from_id_salt("scheduler routing")
                            .width(136.)
                            .selected_text(route_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut state.form.routing_mode,
                                    SessionRoutingMode::Inherit,
                                    t("继承全局", "Follow global", "全体設定に従う"),
                                );
                                ui.selectable_value(
                                    &mut state.form.routing_mode,
                                    SessionRoutingMode::Off,
                                    t("关闭", "Off", "オフ"),
                                );
                                ui.selectable_value(
                                    &mut state.form.routing_mode,
                                    SessionRoutingMode::Group,
                                    t("指定路由组", "Specific group", "グループを指定"),
                                );
                            });
                    });
                },
            );
        },
    );
    ui.add_space(18.);

    // 7. Footer action bar
    let draft_result = state.form.to_draft();
    let is_valid = draft_result.is_ok();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(10., 0.);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(task) = selected_task {
                let dirty = !state.form.matches_task(task);
                ui.add_enabled_ui(dirty && is_valid, |ui| {
                    if settings_primary_button(ui, t("保存修改", "Save changes", "変更を保存"))
                        .clicked()
                        && let Ok(draft) = draft_result
                    {
                        actions.push(SchedulerAction::Update {
                            id: task.id.clone(),
                            draft,
                        });
                    }
                });
                if dirty
                    && ui
                        .add(
                            Button::new(
                                RichText::new(t("重置", "Reset", "リセット"))
                                    .size(12.5)
                                    .color(palette.muted),
                            )
                            .corner_radius(7)
                            .min_size(vec2(0., 28.)),
                        )
                        .clicked()
                {
                    state.form = TaskForm::from_task(task);
                    state.error = None;
                }
            } else {
                ui.add_enabled_ui(is_valid, |ui| {
                    if settings_primary_button(ui, t("创建任务", "Create task", "タスクを作成"))
                        .clicked()
                        && let Ok(draft) = draft_result
                    {
                        actions.push(SchedulerAction::Create(draft));
                    }
                });
                if !tasks.is_empty()
                    && ui
                        .add(
                            Button::new(
                                RichText::new(t("取消", "Cancel", "キャンセル"))
                                    .size(12.5)
                                    .color(palette.muted),
                            )
                            .corner_radius(7)
                            .min_size(vec2(0., 28.)),
                        )
                        .clicked()
                {
                    state.creating = false;
                    state.error = None;
                }
            }

            let left_width = ui.available_width().max(1.);
            ui.allocate_ui_with_layout(
                vec2(left_width, 28.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(t(
                                "仅在本机 Naro 运行时触发，离线期间错过的任务不会补跑。",
                                "Runs only while Naro is open on this computer; missed runs are skipped.",
                                "この端末で Naro の起動中のみ実行され、停止中の分は補完されません。",
                            ))
                            .size(11.5)
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                },
            );
        });
    });
}

fn time_picker_row(ui: &mut Ui, hour: &mut u8, minute: &mut u8, language: Language) {
    let palette = Palette::of(ui);
    let t = |zh, en, ja| tr(language, zh, en, ja);
    settings_row(
        ui,
        t("执行时间", "Run time", "実行時刻"),
        Some(t(
            "按本机当前时区触发。",
            "Uses this computer's local time zone.",
            "この端末のローカルタイムゾーンで実行されます。",
        )),
        |ui| {
            let right_w = (ui.available_width() * 0.48).clamp(210., 250.);
            ui.allocate_ui_with_layout(
                vec2(right_w, 0.),
                Layout::top_down(Align::Max),
                |ui| {
                    ui.set_width(right_w);
                    ui.spacing_mut().item_spacing = vec2(6., 6.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 0.);
                        egui::ComboBox::from_id_salt("scheduler hour")
                            .width(66.)
                            .selected_text(format!("{:02}", *hour))
                            .show_ui(ui, |ui| {
                                for h in 0..24u8 {
                                    ui.selectable_value(hour, h, format!("{h:02}"));
                                }
                            });
                        ui.label(RichText::new(":").size(14.).strong().color(palette.muted));
                        egui::ComboBox::from_id_salt("scheduler minute")
                            .width(66.)
                            .selected_text(format!("{:02}", *minute))
                            .show_ui(ui, |ui| {
                                for m in (0..60u8).step_by(5) {
                                    ui.selectable_value(minute, m, format!("{m:02}"));
                                }
                                ui.separator();
                                for m in 0..60u8 {
                                    if m % 5 != 0 {
                                        ui.selectable_value(minute, m, format!("{m:02}"));
                                    }
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4., 0.);
                        for &(h, m, label) in &[
                            (9u8, 0u8, "09:00"),
                            (12, 0, "12:00"),
                            (18, 0, "18:00"),
                            (21, 0, "21:00"),
                        ] {
                            let active = *hour == h && *minute == m;
                            if chip_button(ui, label, active).clicked() {
                                *hour = h;
                                *minute = m;
                            }
                        }
                    });
                },
            );
        },
    );
}

fn weekday_picker_row(ui: &mut Ui, weekdays: &mut [bool; 7], language: Language) {
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let labels = match language {
        Language::Chinese => ["一", "二", "三", "四", "五", "六", "日"],
        Language::English => ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
        Language::Japanese => ["月", "火", "水", "木", "金", "土", "日"],
    };
    settings_row(
        ui,
        t("重复星期", "Days of week", "曜日"),
        None,
        |ui| {
            let right_w = (ui.available_width() * 0.52).clamp(230., 268.);
            ui.allocate_ui_with_layout(
                vec2(right_w, 0.),
                Layout::top_down(Align::Max),
                |ui| {
                    ui.set_width(right_w);
                    ui.spacing_mut().item_spacing = vec2(4., 6.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4., 0.);
                        for i in 0..7 {
                            if chip_button(ui, labels[i], weekdays[i]).clicked() {
                                weekdays[i] = !weekdays[i];
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4., 0.);
                        let is_workdays =
                            *weekdays == [true, true, true, true, true, false, false];
                        let is_weekend =
                            *weekdays == [false, false, false, false, false, true, true];
                        let is_all = weekdays.iter().all(|&d| d);
                        if chip_button(ui, t("工作日", "Weekdays", "平日"), is_workdays).clicked() {
                            *weekdays = [true, true, true, true, true, false, false];
                        }
                        if chip_button(ui, t("周末", "Weekends", "週末"), is_weekend).clicked() {
                            *weekdays = [false, false, false, false, false, true, true];
                        }
                        if chip_button(ui, t("每天", "Every day", "毎日"), is_all).clicked() {
                            *weekdays = [true; 7];
                        }
                    });
                },
            );
        },
    );
}

fn cron_picker_row(ui: &mut Ui, expression: &mut String, language: Language) {
    let t = |zh, en, ja| tr(language, zh, en, ja);
    settings_row(
        ui,
        t("Cron 表达式", "Cron expression", "Cron 式"),
        Some(t(
            "5 段格式：分 时 日 月 周（例如 0 9 * * 1-5 表示工作日 09:00）。",
            "5 fields: min hour dom month dow (e.g. 0 9 * * 1-5 for weekdays 09:00).",
            "5 項目：分 時 日 月 曜日（例：0 9 * * 1-5 は平日 09:00）。",
        )),
        |ui| {
            let right_w = (ui.available_width() * 0.54).clamp(240., 310.);
            ui.allocate_ui_with_layout(
                vec2(right_w, 0.),
                Layout::top_down(Align::Max),
                |ui| {
                    ui.set_width(right_w);
                    ui.spacing_mut().item_spacing = vec2(6., 6.);
                    ui.allocate_ui_with_layout(
                        vec2(right_w, 30.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            settings_input(
                                ui,
                                ui.make_persistent_id("scheduler cron input"),
                                expression,
                                "0 9 * * 1-5",
                            );
                        },
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4., 0.);
                        for &(expr, label_zh, label_en, label_ja) in &[
                            ("30 9 * * 1-5", "工作日 9:30", "Weekdays 9:30", "平日 9:30"),
                            ("0 9 * * *", "每天 9:00", "Daily 9:00", "毎日 9:00"),
                            ("0 * * * *", "每小时", "Hourly", "毎時"),
                            ("*/30 * * * *", "每 30 分", "Every 30m", "30分毎"),
                        ] {
                            let active = expression.trim() == expr;
                            if chip_button(ui, tr(language, label_zh, label_en, label_ja), active)
                                .clicked()
                            {
                                *expression = expr.to_owned();
                            }
                        }
                    });
                },
            );
        },
    );
}

fn chip_button(ui: &mut Ui, label: &str, active: bool) -> egui::Response {
    let palette = Palette::of(ui);
    let text = RichText::new(label).size(11.5).color(if active {
        palette.accent
    } else {
        palette.muted
    });
    let text = if active { text.strong() } else { text };
    let button = Button::new(text)
        .fill(if active { palette.tint } else { palette.soft })
        .stroke(Stroke::new(
            1.,
            if active {
                palette.tint_line
            } else {
                palette.line
            },
        ))
        .corner_radius(6)
        .min_size(vec2(28., 24.));
    ui.add(button).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn status_pill(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(fg));
        });
}

fn banner(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) {
    surface(Palette::of(ui), fill, Margin::symmetric(12, 9))
        .corner_radius(8)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(text).size(12.5).color(fg)).wrap());
        });
}

fn run_status_badge(
    language: Language,
    status: ScheduleRunStatus,
    palette: Palette,
) -> (&'static str, Color32, Color32) {
    match status {
        ScheduleRunStatus::Running => (
            tr(language, "运行中", "Running", "実行中"),
            palette.tint,
            palette.accent,
        ),
        ScheduleRunStatus::Success => (
            tr(language, "成功", "Success", "成功"),
            palette.online_bg,
            palette.online,
        ),
        ScheduleRunStatus::Failed => (
            tr(language, "失败", "Failed", "失敗"),
            palette.danger_surface,
            palette.danger,
        ),
        ScheduleRunStatus::Stopped => (
            tr(language, "已停止", "Stopped", "停止"),
            palette.soft,
            palette.muted,
        ),
    }
}

pub(in crate::desktop) fn format_rule_summary(language: Language, rule: &ScheduleRule) -> String {
    match rule {
        ScheduleRule::Daily { hour, minute } => {
            format!(
                "{} {:02}:{:02}",
                tr(language, "每天", "Daily", "毎日"),
                hour,
                minute
            )
        }
        ScheduleRule::Weekly { days, hour, minute } => {
            let day_text = if days == &[1, 2, 3, 4, 5] {
                tr(language, "工作日", "Weekdays", "平日").to_owned()
            } else if days == &[6, 7] {
                tr(language, "周末", "Weekends", "週末").to_owned()
            } else if days == &[1, 2, 3, 4, 5, 6, 7] {
                tr(language, "每天", "Daily", "毎日").to_owned()
            } else {
                let names = match language {
                    Language::Chinese => ["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
                    Language::English => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
                    Language::Japanese => ["月", "火", "水", "木", "金", "土", "日"],
                };
                days.iter()
                    .filter_map(|&d| names.get((d.saturating_sub(1)) as usize).copied())
                    .collect::<Vec<_>>()
                    .join("、")
            };
            format!("{day_text} {hour:02}:{minute:02}")
        }
        ScheduleRule::Cron { expression } => format!("Cron · {expression}"),
        ScheduleRule::Interval { minutes } => format!(
            "{} {} {}",
            tr(language, "每", "Every", "毎"),
            minutes,
            tr(language, "分钟", "min", "分")
        ),
    }
}

fn format_unix_local(unix_secs: u64) -> String {
    let Ok(secs) = i64::try_from(unix_secs) else {
        return "—".into();
    };
    Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "—".into())
}

fn format_unix_local_short(unix_secs: u64) -> String {
    let Ok(secs) = i64::try_from(unix_secs) else {
        return "—".into();
    };
    Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|dt| dt.format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "—".into())
}

fn format_relative_future(language: Language, target_secs: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let diff = target_secs.saturating_sub(now);
    if diff < 60 {
        return tr(language, "1 分钟内", "< 1 min", "1分以内").to_owned();
    }
    let mins = diff / 60;
    if mins < 60 {
        return match language {
            Language::Chinese => format!("{mins} 分钟后"),
            Language::English => format!("in {mins} min"),
            Language::Japanese => format!("{mins}分後"),
        };
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    if hours < 24 {
        return match language {
            Language::Chinese => {
                if rem_mins == 0 {
                    format!("{hours} 小时后")
                } else {
                    format!("{hours} 小时 {rem_mins} 分后")
                }
            }
            Language::English => {
                if rem_mins == 0 {
                    format!("in {hours}h")
                } else {
                    format!("in {hours}h {rem_mins}m")
                }
            }
            Language::Japanese => {
                if rem_mins == 0 {
                    format!("{hours}時間後")
                } else {
                    format!("{hours}時間{rem_mins}分後")
                }
            }
        };
    }
    let days = hours / 24;
    match language {
        Language::Chinese => format!("{days} 天后"),
        Language::English => format!("in {days}d"),
        Language::Japanese => format!("{days}日後"),
    }
}

fn permission_category(language: Language, provider: Provider) -> &'static str {
    language.text(if provider == Provider::Antigravity {
        "CLI 执行模式"
    } else {
        "权限"
    })
}

fn permission_label<'a>(
    language: Language,
    catalog: Option<&'a ModelCatalog>,
    id: Option<&'a str>,
) -> Option<&'a str> {
    let id = id?;
    let choice =
        catalog.and_then(|catalog| catalog.permission_modes.iter().find(|mode| mode.id == id));
    Some(choice.map_or(id, |mode| language.text(&mode.label)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_daily_weekly_and_cron_form_drafts() {
        let mut form = TaskForm {
            name: "每日汇总".into(),
            folder: " /tmp ".into(),
            prompt: " summarize\n".into(),
            rule_kind: RuleKind::Daily,
            hour: 9,
            minute: 30,
            ..Default::default()
        };
        let draft = form.to_draft().unwrap();
        assert_eq!(draft.name, "每日汇总");
        assert_eq!(draft.folder, "/tmp");
        assert_eq!(draft.prompt, " summarize\n");
        assert_eq!(draft.rule, ScheduleRule::Daily { hour: 9, minute: 30 });

        form.rule_kind = RuleKind::Weekly;
        form.weekdays = [false; 7];
        assert!(form.to_draft().is_err());
        form.weekdays = [true, false, true, false, false, false, false];
        let draft = form.to_draft().unwrap();
        assert_eq!(
            draft.rule,
            ScheduleRule::Weekly {
                days: vec![1, 3],
                hour: 9,
                minute: 30
            }
        );

        form.rule_kind = RuleKind::Cron;
        form.cron_expression = "invalid".into();
        assert!(form.to_draft().is_err());
        form.cron_expression = "0 9 * * 1-5".into();
        let draft = form.to_draft().unwrap();
        assert_eq!(
            draft.rule,
            ScheduleRule::Cron {
                expression: "0 9 * * 1-5".into()
            }
        );

        form.conversation_mode = ConversationTargetMode::ReuseConversation;
        assert!(form.to_draft().is_err());
        form.conversation_id = Some("conv-123".into());
        let draft = form.to_draft().unwrap();
        assert_eq!(draft.conversation_id.as_deref(), Some("conv-123"));
    }

    #[test]
    fn renders_full_page_scheduler_for_empty_and_existing_tasks() {
        let ctx = egui::Context::default();
        super::super::setup(&ctx);
        Language::Chinese.apply(&ctx);
        let catalogs = ModelCatalogCache::default();
        let header = WindowHeader::default();
        let projects = [ProjectOption {
            name: "Naro".into(),
            root_path: "/tmp/naro".into(),
        }];
        let conversations = [ConversationOption {
            id: "conv-1".into(),
            title: "每日巡检会话".into(),
            cwd: "/tmp/naro".into(),
            provider: Provider::Codex,
        }];
        let tasks = [ScheduledTask {
            id: "task-1".into(),
            name: "每日代码巡检".into(),
            display_name: "每日代码巡检".into(),
            provider: Provider::Codex,
            selection: ModelSelection::default(),
            permission_mode: None,
            routing_mode: SessionRoutingMode::Inherit,
            routing_group_id: None,
            folder: "/tmp/naro".into(),
            conversation_id: Some("conv-1".into()),
            prompt: "检查今天的变更".into(),
            rule: ScheduleRule::Weekly {
                days: vec![1, 2, 3, 4, 5],
                hour: 9,
                minute: 30,
            },
            next_run_at: 1_800_000_000,
            enabled: true,
            last_run: Some(ScheduleRunRecord {
                run_id: Some("run-1".into()),
                conversation_id: Some("conv-1".into()),
                started_at: 1_799_900_000,
                finished_at: Some(1_799_900_060),
                status: ScheduleRunStatus::Success,
                error: None,
                manual: false,
            }),
            recent_runs: vec![],
        }];

        let mut state = SchedulerState {
            open: true,
            ..Default::default()
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1160., 792.));

        // Render empty state
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                show_scheduler_page(
                    ctx,
                    &header,
                    &mut state,
                    &[],
                    &projects,
                    &conversations,
                    &catalogs,
                    &Provider::ALL,
                    &[],
                    Provider::Codex,
                    "/tmp/naro",
                );
            },
        );

        // Render with existing task selected
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                show_scheduler_page(
                    ctx,
                    &header,
                    &mut state,
                    &tasks,
                    &projects,
                    &conversations,
                    &catalogs,
                    &Provider::ALL,
                    &[],
                    Provider::Codex,
                    "/tmp/naro",
                );
            },
        );
        assert_eq!(state.selected_id.as_deref(), Some("task-1"));
        assert_eq!(state.form.name, "每日代码巡检");
        assert_eq!(
            state.form.conversation_mode,
            ConversationTargetMode::ReuseConversation
        );
    }

    #[test]
    fn scheduler_row_labels_align_and_never_collapse_vertically() {
        let ctx = egui::Context::default();
        super::super::setup(&ctx);
        Language::Chinese.apply(&ctx);
        let catalogs = ModelCatalogCache::default();
        let header = WindowHeader::default();
        let projects = [ProjectOption {
            name: "Naro".into(),
            root_path: "/tmp/naro".into(),
        }];
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1160., 1200.));

        for (kind, expected_labels) in [
            (
                RuleKind::Daily,
                vec!["任务名称", "工作目录", "会话方式", "触发方式", "执行时间", "模型设置"],
            ),
            (
                RuleKind::Weekly,
                vec!["任务名称", "触发方式", "重复星期", "执行时间", "模型设置"],
            ),
            (
                RuleKind::Cron,
                vec!["任务名称", "触发方式", "Cron 表达式", "模型设置"],
            ),
        ] {
            let mut state = SchedulerState {
                open: true,
                creating: true,
                ..Default::default()
            };
            state.form.rule_kind = kind;
            let mut run = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        show_scheduler_page(
                            ctx,
                            &header,
                            &mut state,
                            &[],
                            &projects,
                            &[],
                            &catalogs,
                            &Provider::ALL,
                            &[],
                            Provider::Codex,
                            "/tmp/naro",
                        );
                    },
                )
            };
            let _ = run();
            let output = run();
            let mut left_xs = Vec::new();
            for label in expected_labels {
                let rect = output
                    .shapes
                    .iter()
                    .find_map(|clipped| {
                        let egui::Shape::Text(text) = &clipped.shape else {
                            return None;
                        };
                        (text.galley.text() == label).then(|| text.visual_bounding_rect())
                    })
                    .unwrap_or_else(|| panic!("missing label `{label}`"));
                assert!(
                    rect.height() < 30.0,
                    "label `{label}` wrapped vertically: rect={rect:?}"
                );
                left_xs.push((label, rect.left()));
            }
            let base_x = left_xs[0].1;
            for (label, x) in &left_xs {
                assert!(
                    (x - base_x).abs() <= 1.5,
                    "label `{label}` misaligned: x={x}, expected ~{base_x} (all: {left_xs:?})"
                );
            }
        }
    }
}
