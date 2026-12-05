use super::scheduler::{self, ScheduledTask, SchedulerAction};
use super::*;

impl Desktop {
    pub(super) fn paint_scheduler(&mut self, ctx: &egui::Context) {
        if !self.scheduled_tasks.open {
            return;
        }
        let routing_groups = crate::settings::task_routing_config()
            .unwrap_or_default()
            .groups;
        let Some(scheduler) = &self.scheduler else {
            egui::Window::new(self.language.text("定时任务"))
                .open(&mut self.scheduled_tasks.open)
                .show(ctx, |ui| {
                    ui.label("定时任务服务不可用，请检查启动错误。");
                });
            return;
        };
        let tasks = match scheduler.list() {
            Ok(tasks) => tasks
                .into_iter()
                .map(|task| ScheduledTask {
                    id: task.id,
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
                    prompt: task.request.prompt,
                    interval_minutes: task.interval_minutes,
                    enabled: task.enabled,
                })
                .collect::<Vec<_>>(),
            Err(error) => {
                self.scheduled_tasks.error = Some(error);
                Vec::new()
            }
        };
        let mut refresh_models = false;
        for action in scheduler::show_scheduler(
            ctx,
            &mut self.scheduled_tasks,
            &tasks,
            &self.model_catalogs,
            &routing_groups,
        ) {
            let result = match action {
                SchedulerAction::RefreshModels => {
                    refresh_models = true;
                    continue;
                }
                SchedulerAction::ChooseFolder => {
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        self.scheduled_tasks.folder = path.to_string_lossy().into_owned();
                    }
                    Ok(())
                }
                SchedulerAction::Delete { id } => scheduler.delete(&id),
                SchedulerAction::SetEnabled { id, enabled } => scheduler.set_enabled(&id, enabled),
                SchedulerAction::Create(draft) => {
                    let request = TurnRequest {
                        materials_only: false,
                        orchestration: None,
                        helper_tools: None,
                        provider: draft.provider,
                        conversation_id: None,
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
                        local_files: vec![],
                    };
                    scheduler
                        .create(request, draft.interval_minutes)
                        .and_then(|task| {
                            if !draft.enabled {
                                scheduler.set_enabled(&task.id, false)?;
                            }
                            Ok(())
                        })
                        .map(|()| self.scheduled_tasks.created())
                }
            };
            self.scheduled_tasks.error = result.err();
        }
        if self.scheduled_tasks.open {
            // Schedules run on this computer even when the active workspace is remote.
            self.load_local_models(ctx, self.scheduled_tasks.provider, refresh_models);
        }
    }
}
