use super::scheduler::{
    self, ConversationOption, ProjectOption, ScheduledTask, ScheduledTaskDraft, SchedulerAction,
};
use super::*;
use crate::scheduler::ScheduleRunStatus;

impl Desktop {
    pub(super) fn paint_scheduler_page(&mut self, ctx: &egui::Context, header: &WindowHeader) {
        if !self.scheduled_tasks.open {
            return;
        }
        let routing_groups = crate::settings::task_routing_config()
            .unwrap_or_default()
            .groups;
        let Some(scheduler) = &self.scheduler else {
            let palette = Palette::from_context(ctx);
            window_header(
                ctx,
                "scheduler-header-unavailable",
                WINDOW_BUTTONS_INSET,
                header,
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(self.language.text("定时任务"))
                            .size(13.5)
                            .strong()
                            .color(palette.ink),
                    );
                    self.header_drag_area(ui);
                },
            );
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(palette.canvas))
                .show(ctx, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("定时任务服务不可用，请检查启动错误。")
                                    .size(14.)
                                    .color(palette.muted),
                            );
                            ui.add_space(12.);
                            if ui.button(self.language.text("返回会话")).clicked() {
                                self.scheduled_tasks.open = false;
                            }
                        });
                    });
                });
            return;
        };

        let tasks = match scheduler.list() {
            Ok(tasks) => tasks
                .into_iter()
                .filter_map(|task| {
                    let rule = task.effective_rule().ok()?;
                    let display_name = task.display_name();
                    Some(ScheduledTask {
                        id: task.id,
                        name: task.name,
                        display_name,
                        provider: task.request.provider,
                        selection: ModelSelection {
                            model: task.request.options.model,
                            reasoning_effort: task.request.options.reasoning_effort,
                            fast_mode: task.request.options.fast_mode,
                        },
                        permission_mode: task.request.options.permission_mode,
                        routing_mode: task.request.routing_mode.unwrap_or_default(),
                        routing_group_id: task.request.routing_group_id,
                        folder: task.request.cwd.to_string_lossy().into_owned(),
                        conversation_id: task.request.conversation_id,
                        prompt: task.request.prompt,
                        rule,
                        next_run_at: task.next_run_at,
                        enabled: task.enabled,
                        last_run: task.last_run,
                        recent_runs: task.recent_runs,
                    })
                })
                .collect::<Vec<_>>(),
            Err(error) => {
                self.scheduled_tasks.error = Some(error);
                Vec::new()
            }
        };

        let has_running = tasks.iter().any(|task| {
            task.last_run
                .as_ref()
                .is_some_and(|r| r.status == ScheduleRunStatus::Running)
        });
        if has_running {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }

        // Schedules always run locally on this computer; prefer local projects/conversations.
        let (projects, conversations) = if self.remote.is_none() {
            let projects = self
                .projects
                .iter()
                .filter(|p| !p.archived)
                .map(|p| ProjectOption {
                    name: p.name.clone(),
                    root_path: p.root_path.to_string_lossy().into_owned(),
                })
                .collect();
            let conversations = self
                .conversations
                .iter()
                .filter(|c| !c.archived)
                .map(|c| ConversationOption {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    cwd: c.cwd.to_string_lossy().into_owned(),
                    provider: c.last_provider,
                })
                .collect();
            (projects, conversations)
        } else if let Ok(snapshot) = self.service.workspace_snapshot(false) {
            let projects = snapshot
                .projects
                .into_iter()
                .map(|p| ProjectOption {
                    name: p.name,
                    root_path: p.root_path.to_string_lossy().into_owned(),
                })
                .collect();
            let conversations = snapshot
                .conversations
                .into_iter()
                .map(|c| ConversationOption {
                    id: c.id,
                    title: c.title,
                    cwd: c.cwd.to_string_lossy().into_owned(),
                    provider: c.last_provider,
                })
                .collect();
            (projects, conversations)
        } else {
            (Vec::new(), Vec::new())
        };

        let default_folder = self.folder.to_string_lossy().into_owned();
        let default_provider = self.view.target_provider;
        let mut refresh_models = false;
        let mut open_conversation_id: Option<String> = None;
        let mut refresh_workspace = false;

        let available_providers = self.available_engines();
        for action in scheduler::show_scheduler_page(
            ctx,
            header,
            &mut self.scheduled_tasks,
            &tasks,
            &projects,
            &conversations,
            &self.model_catalogs,
            &available_providers,
            &routing_groups,
            default_provider,
            &default_folder,
        ) {
            match action {
                SchedulerAction::Back => {
                    self.scheduled_tasks.open = false;
                }
                SchedulerAction::RefreshModels => {
                    refresh_models = true;
                }
                SchedulerAction::ChooseFolder => {
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        self.scheduled_tasks
                            .set_folder(path.to_string_lossy().into_owned());
                    }
                }
                SchedulerAction::Delete { id } => match scheduler.delete(&id) {
                    Ok(()) => self.scheduled_tasks.on_deleted(&id),
                    Err(err) => self.scheduled_tasks.error = Some(err),
                },
                SchedulerAction::SetEnabled { id, enabled } => {
                    if let Err(err) = scheduler.set_enabled(&id, enabled) {
                        self.scheduled_tasks.error = Some(err);
                    } else {
                        self.scheduled_tasks.error = None;
                    }
                }
                SchedulerAction::RunNow { id } => match scheduler.run_now(&id) {
                    Ok(_) => {
                        self.scheduled_tasks.on_run_now();
                        refresh_workspace = true;
                    }
                    Err(err) => self.scheduled_tasks.error = Some(err),
                },
                SchedulerAction::Create(draft) => {
                    let enabled = draft.enabled;
                    let name = draft.name.clone();
                    let rule = draft.rule.clone();
                    let request = build_turn_request(draft);
                    match scheduler.create(name, request, rule, enabled) {
                        Ok(task) => self.scheduled_tasks.on_created(task.id),
                        Err(err) => self.scheduled_tasks.error = Some(err),
                    }
                }
                SchedulerAction::Update { id, draft } => {
                    let enabled = draft.enabled;
                    let name = draft.name.clone();
                    let rule = draft.rule.clone();
                    let request = build_turn_request(draft);
                    match scheduler.update_schedule(&id, name, request, rule, enabled) {
                        Ok(_) => self.scheduled_tasks.on_updated(),
                        Err(err) => self.scheduled_tasks.error = Some(err),
                    }
                }
                SchedulerAction::OpenConversation { conversation_id } => {
                    open_conversation_id = Some(conversation_id);
                }
            }
        }

        if refresh_workspace {
            self.refresh_inventory(ctx, false);
        }

        if let Some(conv_id) = open_conversation_id {
            self.open_scheduled_conversation(ctx, &conv_id);
        }

        if self.scheduled_tasks.open {
            // Schedules run on this computer even when the active workspace is remote.
            self.load_local_models(ctx, self.scheduled_tasks.provider(), refresh_models);
        }
    }

    pub(super) fn enabled_scheduled_task_count(&self) -> usize {
        self.scheduler
            .as_ref()
            .and_then(|s| s.list().ok())
            .map(|tasks| tasks.into_iter().filter(|t| t.enabled).count())
            .unwrap_or(0)
    }

    fn open_scheduled_conversation(&mut self, ctx: &egui::Context, conversation_id: &str) {
        self.scheduled_tasks.open = false;
        if self.remote.is_none()
            && let Some(conv) = self
                .conversations
                .iter()
                .find(|c| c.id == conversation_id)
                .cloned()
        {
            self.open(ctx, conv);
            return;
        }
        if let Ok(snapshot) = self.service.workspace_snapshot(true)
            && let Some(conv) = snapshot
                .conversations
                .into_iter()
                .find(|c| c.id == conversation_id)
        {
            if self.remote.is_some() {
                self.return_to_local(ctx);
            }
            self.open(ctx, conv);
            return;
        }
        if let Some(run) = self.service.active_run(conversation_id) {
            if self.remote.is_some() {
                self.return_to_local(ctx);
            }
            self.open_run(ctx, run);
        }
    }
}

fn build_turn_request(draft: ScheduledTaskDraft) -> TurnRequest {
    TurnRequest {
        materials_only: false,
        orchestration: None,
        helper_tools: None,
        provider: draft.provider,
        conversation_id: draft.conversation_id,
        client_message_id: None,
        session_id: None,
        cwd: PathBuf::from(draft.folder),
        additional_directories: vec![],
        context_files: vec![],
        agent: None,
        worktree: None,
        project_id: None,
        routing_enabled: None,
        routing_mode: Some(draft.routing_mode),
        routing_group_id: draft.routing_group_id,
        options: ModelOptions {
            model: draft.selection.model,
            reasoning_effort: draft.selection.reasoning_effort,
            fast_mode: draft.selection.fast_mode,
            permission_mode: draft.permission_mode,
            approval_policy: None,
            collaboration_mode: None,
        },
        prompt: draft.prompt,
        images: vec![],
        conversation_reference_ids: Vec::new(),
        local_files: vec![],
    }
}
