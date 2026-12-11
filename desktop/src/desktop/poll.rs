use super::*;

impl Desktop {
    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        for target in self.notifications.drain_clicked() {
            self.open_notification_target(ctx, target);
        }
        while let Ok((workspace, event)) = self.inbox.try_recv() {
            match event {
                Update::Submitted(message_id, result) => self.finish_submission(message_id, result),
                // Catalog warmup belongs to its authenticated scope, not the panel that
                // started it. It may finish while another device is displayed.
                Update::Models(scope, provider, id, result) => {
                    self.finish_models(scope, provider, id, result);
                }
                Update::AccountLoaded(token, result) => {
                    // The account directory is shared by all workspaces.
                    if self.account_loading.as_ref() != Some(&token) {
                        continue;
                    }
                    self.account_loading = None;
                    if self
                        .gateway
                        .remote_account()
                        .is_none_or(|account| account.session_token != token)
                    {
                        continue;
                    }
                    match result {
                        Ok(info) => {
                            self.account_info = Some(info);
                            self.account_error = None;
                        }
                        Err(err) => self.account_error = Some(err),
                    }
                }
                Update::PairingPolled(request_id, result) => {
                    self.pairing_poll_in_flight = false;
                    let Some(pending) = self
                        .pending_remote_pairing
                        .as_mut()
                        .filter(|pending| pending.request_id == request_id)
                    else {
                        continue;
                    };
                    match result {
                        Ok(remote::PairingPollResult::Pending(code)) => {
                            pending.verification_code = code;
                        }
                        Ok(remote::PairingPollResult::Approved(remote)) => {
                            self.pending_remote_pairing = None;
                            self.finish_device_connection(ctx, remote);
                        }
                        Err(error) => {
                            self.pending_remote_pairing = None;
                            self.target_device_error = Some(error);
                        }
                    }
                }
                Update::SidebarPinSaved(target, sent, result) => {
                    self.finish_sidebar_pin(ctx, target, sent, result);
                }
                Update::AttentionRead(id, succeeded) => {
                    self.finish_attention_read(id, succeeded);
                }
                _ if workspace != self.workspace_epoch => {}
                Update::Connected(token, _) | Update::PairingStarted(token, _)
                    if self
                        .gateway
                        .remote_account()
                        .is_none_or(|account| account.session_token != token) => {}
                Update::Connected(_, result) => {
                    self.target_device_pending = false;
                    self.pending_remote_pairing = None;
                    match result {
                        Ok(remote) => self.finish_device_connection(ctx, remote),
                        Err(error) => self.target_device_error = Some(error),
                    }
                }
                Update::PairingStarted(_, result) => {
                    self.target_device_pending = false;
                    match result {
                        Ok(pending) => {
                            self.pending_remote_pairing = Some(pending);
                            self.last_pairing_poll = Instant::now();
                            self.target_device_error = None;
                            self.device_tab = ui::DeviceTab::Connect;
                            self.pair_dialog = true;
                        }
                        Err(error) => self.target_device_error = Some(error),
                    }
                }
                Update::LoginStarted(result) => match result {
                    Ok(pending) => {
                        ctx.open_url(egui::OpenUrl::new_tab(pending.auth_url.clone()));
                        self.login_pending = Some(pending);
                        self.last_login_poll = Instant::now();
                        self.relay_note =
                            Some("已在系统浏览器打开第三方登录页，完成授权后将自动返回…".into());
                    }
                    Err(error) => self.relay_note = Some(error),
                },
                Update::LoginPolled(poll) => {
                    self.login_poll_in_flight = false;
                    match poll {
                        account::NativeLoginPoll::Pending => {}
                        account::NativeLoginPoll::Failed(err) => {
                            self.login_pending = None;
                            self.relay_note = Some(err);
                        }
                        account::NativeLoginPoll::Completed {
                            session_token,
                            user_id,
                            provider,
                        } => {
                            let relay_url = self
                                .login_pending
                                .take()
                                .map(|p| p.relay_url)
                                .unwrap_or_else(|| self.relay_url.clone());
                            let device_id = self.gateway.device_id();
                            let device_name = self.gateway.device_name().to_owned();
                            let ack = self.relay_acknowledged_url.clone();
                            // Save temporary account with session_token, then register this computer
                            let partial = crate::web::RemoteAccount {
                                relay_url: relay_url.clone(),
                                user_id,
                                provider,
                                session_token: session_token.clone(),
                                device_id: device_id.clone(),
                                device_url: format!("{relay_url}/devices/{device_id}/"),
                                relay_token: String::new(),
                                acknowledged_relay_url: ack,
                            };
                            self.shared_computers = account::saved_shared_computers(&partial);
                            let _ = self.gateway.bind_remote_account(partial);
                            self.relay_note = Some("登录成功，正在绑定本机到中继服务器…".into());
                            self.background(ctx, move |_| {
                                Update::DeviceRegistered(account::register_this_computer(
                                    &relay_url,
                                    &session_token,
                                    &device_id,
                                    &device_name,
                                ))
                            });
                        }
                    }
                }
                Update::DeviceRegistered(result) => match result {
                    Ok(reg) => {
                        if let Some(mut acct) = self.gateway.remote_account() {
                            acct.device_id = reg.device_id;
                            acct.device_url = reg.device_url;
                            acct.relay_token = reg.relay_token;
                            acct.user_id = reg.user_id;
                            acct.acknowledged_relay_url = Some(acct.relay_url.clone());
                            self.relay_acknowledged_url = acct.acknowledged_relay_url.clone();
                            self.relay_note = self.gateway.bind_remote_account(acct).err();
                        }
                        self.refresh_account_info(ctx);
                    }
                    Err(err) => self.relay_note = Some(err),
                },
                Update::ProvidersLoaded(url, result) => {
                    if self.providers_relay_url.as_deref() != Some(url.as_str()) {
                        continue;
                    }
                    self.providers_loading = false;
                    match result {
                        Ok(list) => {
                            self.configured_providers = Some(
                                list.into_iter()
                                    .filter(|p| p.configured)
                                    .map(|p| p.id)
                                    .collect(),
                            );
                            self.providers_error = None;
                        }
                        Err(err) => {
                            self.configured_providers = None;
                            self.providers_error = Some(err);
                        }
                    }
                }
                Update::PrivacyLoaded(result) => match result {
                    Ok(info) => {
                        self.privacy_info = Some(info);
                        self.privacy_error = None;
                    }
                    Err(err) => self.privacy_error = Some(err),
                },
                Update::AccountDeleted(result) => {
                    self.delete_account_pending = false;
                    match result {
                        Ok(()) => {
                            self.delete_account_confirm = false;
                            self.delete_account_error = None;
                            if let Some(account) = self.gateway.remote_account() {
                                self.shared_computers.clear();
                                account::save_shared_computers(&account, &self.shared_computers);
                            }
                            self.gateway.unbind_remote_account();
                            self.usage_cache.forget_remote();
                            self.account_info = None;
                            self.account_loading = None;
                            self.pending_remote_pairing = None;
                            self.target_device_pending = false;
                            self.target_device_error = None;
                            self.pairing_qr = None;
                            if self.remote.is_some() {
                                self.return_to_local(ctx);
                            }
                            self.inactive_devices.clear();
                            self.note = Some("已删除 Naro 账号及云端数据，并切断远程接入。本机项目与 CLI 历史保持不变。".into());
                        }
                        Err(err) => self.delete_account_error = Some(err),
                    }
                }
                Update::Activity(snapshot_serial, read_revision, result) => {
                    self.activity_pending = false;
                    if snapshot_serial != self.snapshot_serial {
                        self.last_runs = Instant::now() - Duration::from_secs(2);
                        continue;
                    }
                    match result {
                        Ok(mut activity) => {
                            if activity.remote_file_access == Some(false)
                                && !self.collaborations.access_revoked
                            {
                                self.collaborations
                                    .revoke(remote::REMOTE_FILE_ACCESS_DENIED.into());
                                self.view.helper_authorization = collaboration::Draft::default();
                                self.view.helper_forms = ui::HelperForms::default();
                                self.files = files::FileViewer::default();
                                self.markdown = egui_commonmark::CommonMarkCache::default();
                            }
                            self.thumbnails
                                .set_remote_file_access(activity.remote_file_access);
                            #[cfg(any(target_os = "macos", windows))]
                            if let (Some(client), Some(allowed)) =
                                (self.remote.as_ref(), activity.remote_file_access)
                            {
                                self.inline_previews.set_remote_access(ctx, client, allowed);
                            }
                            if self.remote_error.take().is_some() {
                                self.refresh_inventory(ctx, false);
                                self.load_models(ctx, self.view.target_provider, false);
                                self.refresh_outgoing_snapshots(ctx);
                                if self.view.run.is_none() {
                                    self.read_history(ctx, false);
                                }
                            }
                            if read_revision != self.attention_read_revision {
                                activity.activity.attention.clone_from(&self.attention);
                            }
                            self.apply_activity(ctx, activity.activity);
                        }
                        Err(error) => {
                            if collaboration::is_access_denied(&error)
                                && !self.collaborations.access_revoked
                            {
                                self.collaborations.revoke(error.clone());
                                self.view.helper_authorization = collaboration::Draft::default();
                                self.view.helper_forms = ui::HelperForms::default();
                                self.files = files::FileViewer::default();
                                self.markdown = egui_commonmark::CommonMarkCache::default();
                            }
                            self.remote_error = Some(error);
                        }
                    }
                }
                Update::Snapshot(serial, id, result) if serial == self.snapshot_serial => {
                    self.snapshot_pending = false;
                    if self.view.run.as_deref() == Some(&id) {
                        match result {
                            Ok(Some(snapshot)) => {
                                self.snapshot_error = None;
                                self.apply_snapshot(ctx, &id, snapshot);
                            }
                            Ok(None) => {
                                self.recover_missing_run(ctx, id, "");
                            }
                            Err(error) => self.snapshot_error = Some(error),
                        }
                    }
                }
                Update::OutgoingSnapshot(epoch, id, result) if epoch == self.epoch => {
                    match result {
                        Ok(Some(snapshot))
                            if snapshot.status == Status::Running
                                && snapshot.run.id == id
                                && self.view.last_finished.as_ref() != Some(&id)
                                && !self.view.busy() =>
                        {
                            self.view.track_run(&snapshot.run);
                            self.apply_snapshot(ctx, &id, snapshot);
                            self.reset_snapshot_poll();
                        }
                        Ok(Some(snapshot)) => {
                            View::reconcile_messages(&mut self.view.outgoing, &snapshot);
                        }
                        Ok(None) => self.view.mark_missing_run(&id, ""),
                        Err(detail) => self.view.mark_missing_run(&id, &detail),
                    }
                }
                Update::TeamSnapshot(dispatch_id, run_id, result) => {
                    let Some(member) = self.team_workspace.members.get_mut(&dispatch_id) else {
                        continue;
                    };
                    member.snapshot_pending = false;
                    match result {
                        Ok(Some(snapshot)) => {
                            let finished = snapshot.status != Status::Running;
                            member.snapshot = Some(snapshot);
                            if finished && member.direct_run_id.as_deref() == Some(run_id.as_str()) {
                                member.direct_run_id = None;
                            }
                        }
                        Ok(None) => {
                            if member.direct_run_id.as_deref() == Some(run_id.as_str()) {
                                member.direct_run_id = None;
                            }
                        }
                        Err(problem) => member.error = Some(problem),
                    }
                }
                Update::TeamTranscript(dispatch_id, result) => {
                    let Some(member) = self.team_workspace.members.get_mut(&dispatch_id) else {
                        continue;
                    };
                    member.transcript_loading = false;
                    member.last_transcript_refresh = Some(Instant::now());
                    match result {
                        Ok(Some(transcript)) => {
                            member.transcript = transcript;
                            member.transcript_loaded_conv = member.conversation_id.clone();
                            member.transcript_dirty = false;
                            // The finished round is now persisted: drop the stale
                            // snapshot so the same turn isn't shown twice.
                            if member.live_run_id().is_none() {
                                member.snapshot = None;
                            }
                            member.error = None;
                        }
                        Ok(None) => {}
                        Err(problem) => member.error = Some(problem),
                    }
                }
                Update::MemberSubmitted(dispatch_id, result) => {
                    let Some(member) = self.team_workspace.members.get_mut(&dispatch_id) else {
                        continue;
                    };
                    member.pending_send = false;
                    match result {
                        Ok(Some(run)) => {
                            member.direct_run_id = Some(run.id);
                            member.error = None;
                        }
                        Ok(None) => {
                            member.error = None;
                        }
                        Err((failure, draft)) => {
                            member.error = Some(failure.detail.clone());
                            self.note = Some(failure.detail);
                            if self.team_workspace.focused_member_id() == Some(dispatch_id.as_str()) {
                                self.view.show_draft(draft);
                            } else {
                                self.view.other_drafts.push_back(draft);
                            }
                        }
                    }
                }
                Update::TeamStop(dispatch_id, _run_id, result) => {
                    if let Some(member) = self.team_workspace.members.get_mut(&dispatch_id) {
                        member.direct_run_id = None;
                        member.snapshot = None;
                        if let Err(problem) = result {
                            member.error = Some(problem);
                        }
                    }
                }
                Update::Permission(serial, result) if serial == self.permission_serial => {
                    self.finish_permission(result);
                }
                Update::RunCommand(id, command, result) => {
                    self.finish_run_command(ctx, &id, command, result);
                }
                Update::GitStatus(serial, result) => {
                    self.git.apply_status(serial, result);
                }
                Update::GitDiff(serial, result) => {
                    self.git.apply_diff(serial, result);
                }
                Update::GitAction(serial, action, result) => {
                    let refresh = serial == self.git.serial && result.is_err();
                    if let Some(request) = self.git.apply_action(serial, &action, result) {
                        self.load_git_diff(ctx, request);
                    }
                    if refresh {
                        self.refresh_git(ctx);
                    }
                }
                Update::GitCommitMessage(serial, result) => {
                    self.git.apply_generated_message(serial, result);
                }
                Update::RoutingSettings(result) => match result {
                    Ok(payload) => {
                        self.routing_config = payload.config.clone();
                        if let Some(page) = &mut self.settings_page {
                            let mut config = payload.config;
                            if config.groups.is_empty() {
                                config.groups.push(crate::routing::RoutingGroup::default());
                            }
                            let selected = page
                                .routing_selected_group_id
                                .as_deref()
                                .filter(|id| config.group(id).is_some())
                                .map(str::to_owned)
                                .or_else(|| config.active_group_id.clone())
                                .or_else(|| config.groups.first().map(|g| g.id.clone()));
                            let timeout_ms = selected
                                .as_deref()
                                .and_then(|id| config.group(id))
                                .map(|g| g.classifier.timeout_ms)
                                .unwrap_or(crate::routing::DEFAULT_CLASSIFIER_TIMEOUT_MS);
                            page.routing_selected_group_id = selected;
                            page.routing_timeout_text = timeout_ms.to_string();
                            page.routing_config = config;
                            page.routing_presets = payload.presets;
                            page.routing_global_error = None;
                            page.routing_group_error = None;
                        }
                    }
                    Err(error) => {
                        if let Some(page) = &mut self.settings_page {
                            page.routing_global_error = Some(error);
                        }
                    }
                },
                Update::RoutingGlobalSaved(result) => match result {
                    Ok(payload) => {
                        self.routing_config = payload.config.clone();
                        if let Some(page) = &mut self.settings_page {
                            page.routing_config.active_group_id = payload.config.active_group_id;
                            page.routing_global_error = None;
                        }
                    }
                    Err(error) => {
                        if let Some(page) = &mut self.settings_page {
                            page.routing_global_error = Some(error);
                        }
                    }
                },
                Update::RoutingGroupImported(result) => match result {
                    Ok(imported) => {
                        self.routing_config = imported.config.clone();
                        if let Some(page) = &mut self.settings_page {
                            if let Some(group) = imported.config.group(&imported.group_id) {
                                page.routing_timeout_text = group.classifier.timeout_ms.to_string();
                            }
                            page.routing_selected_group_id = Some(imported.group_id);
                            page.routing_config = imported.config;
                            page.routing_editing_custom_rule = None;
                            page.routing_group_error = None;
                            page.routing_import = None;
                            page.routing_feedback = Some("已导入路由组。全局启用状态未改变。");
                        }
                    }
                    Err(error) => {
                        if let Some(dialog) = self
                            .settings_page
                            .as_mut()
                            .and_then(|page| page.routing_import.as_mut())
                        {
                            dialog.pending = false;
                            dialog.error = Some(error);
                        }
                    }
                },
                Update::RoutingGroupSaved(serial, result) => {
                    let mut retry_dirty = false;
                    if let Some(page) = &mut self.settings_page {
                        if serial == page.routing_save_serial {
                            page.routing_saving = false;
                        }
                        retry_dirty = page.routing_save_dirty;
                    }
                    match result {
                        Ok(payload) => {
                            self.routing_config = payload.config.clone();
                            if let Some(page) = &mut self.settings_page
                                && serial == page.routing_save_serial
                                && !page.routing_save_dirty
                            {
                                page.routing_presets = payload.presets;
                                page.routing_group_error = None;
                            }
                        }
                        Err(error) => {
                            if let Some(page) = &mut self.settings_page
                                && serial == page.routing_save_serial
                            {
                                page.routing_group_error = Some(error);
                            }
                        }
                    }
                    if retry_dirty {
                        self.save_current_routing_group(ctx);
                    }
                }
                Update::ReferenceCandidates(request, result) => {
                    if let Some(picker) = &mut self.reference_picker
                        && picker.request == request
                    {
                        picker.result = Some(result);
                    }
                }
                Update::ReferenceLinked(request, result) => {
                    if let Some(picker) = &mut self.reference_picker
                        && picker.request == request
                    {
                        match result {
                            Ok(reference) => {
                                self.view.references.push(reference);
                                self.reference_picker = None;
                                self.restore_composer_focus = true;
                            }
                            Err(error) => {
                                picker.linking = false;
                                picker.link_error = Some(error);
                            }
                        }
                    }
                }
                Update::ReferenceTarget(epoch, id, result)
                    if epoch == self.epoch && self.reference_opening.as_ref() == Some(&id) =>
                {
                    self.finish_reference_open(ctx, id, result);
                }
                Update::ReferenceTakeover(epoch, project_name, result)
                    if epoch == self.epoch && self.reference_takeover_pending =>
                {
                    self.finish_reference_takeover(ctx, project_name, result);
                }
                Update::Workspace(epoch, includes_archived, result)
                    if epoch == self.catalog_epoch =>
                {
                    self.workspace_loading = false;
                    match result {
                        Ok(mut snapshot) => {
                            self.workspace_error = None;
                            if !self.view.busy()
                                && let Some(id) = &self.view.id
                                && let Some(conv) =
                                    snapshot.conversations.iter().find(|row| &row.id == id)
                            {
                                self.view.title = Some(conv.title.clone());
                                self.view.session = Some(conv.clone());
                            }
                            if !includes_archived {
                                snapshot.retain_cached_archive(
                                    &mut self.projects,
                                    &mut self.conversations,
                                );
                            }
                            self.workspace_projects_loaded = true;
                            self.workspace_archive_loaded |= includes_archived;
                            self.projects = snapshot.projects;
                            self.conversations = snapshot.conversations;
                            self.available_engines = snapshot.available_engines;
                            if let Some(available) = &self.available_engines
                                && let Some(&first) = available.first()
                            {
                                if !available.contains(&self.quota_provider) {
                                    self.quota_provider = first;
                                }
                                if self.view.id.is_none()
                                    && !self.view.busy()
                                    && !available.contains(&self.view.target_provider)
                                {
                                    self.view.target_provider = first;
                                }
                                if let Some(state) = &mut self.cli_import
                                    && !available.contains(&state.provider)
                                {
                                    state.provider = first;
                                }
                            }
                            self.merge_confirmed_local_conversations();
                            self.conversation_search.query.clear();
                        }
                        Err(error) => {
                            if collaboration::is_access_denied(&error) {
                                self.projects.clear();
                                self.conversations.clear();
                                self.workspace_projects_loaded = false;
                                self.workspace_archive_loaded = false;
                            }
                            if self.workspace_manual_refresh || !self.workspace_list_loaded() {
                                self.workspace_error = Some(error);
                            }
                        }
                    }
                }
                Update::ProjectAdded(serial, result) => {
                    self.action_pending = false;
                    if let Some(dialog) = &mut self.action_dialog
                        && dialog.id == serial
                    {
                        dialog.pending = false;
                        match result {
                            Ok(project) => {
                                self.action_dialog = None;
                                let folder = project.root_path.clone();
                                let id = project.id.clone();
                                self.projects.retain(|existing| existing.id != id);
                                self.projects.push(project);
                                self.search.clear();
                                self.refresh_inventory(ctx, true);
                                self.new_view(ctx, Some(folder), Some(id));
                                self.restore_composer_focus = true;
                            }
                            Err(error) => dialog.error = Some(error),
                        }
                    } else if let Err(error) = result {
                        self.note = Some(error);
                    } else {
                        self.refresh_inventory(ctx, true);
                    }
                }
                Update::ProjectUpdated(serial, result) => {
                    self.action_pending = false;
                    if let Some(dialog) = &mut self.action_dialog
                        && dialog.id == serial
                    {
                        dialog.pending = false;
                        match result {
                            Ok(project) => {
                                if self.view.is_new()
                                    && self.view.project_id.as_deref() == Some(project.id.as_str())
                                    && self.folder != project.root_path
                                    && self.project_by_id(&project.id)
                                        .is_some_and(|previous| previous.root_path == self.folder)
                                {
                                    self.folder = project.root_path;
                                    self.view.clear_startup_settings();
                                }
                                self.action_dialog = None;
                                self.refresh_inventory(ctx, true);
                            }
                            Err(error) => dialog.error = Some(error),
                        }
                    } else if let Err(error) = result {
                        self.note = Some(error);
                    } else {
                        self.refresh_inventory(ctx, true);
                    }
                }
                Update::ProjectDeleted(serial, project_id, result) => {
                    self.action_pending = false;
                    if result.is_ok() {
                        self.projects.retain(|project| project.id != project_id);
                        self.conversations
                            .retain(|conv| conv.project_id != project_id);
                    }
                    if let Some(dialog) = &mut self.action_dialog
                        && dialog.id == serial
                    {
                        dialog.pending = false;
                        match result {
                            Ok(()) => {
                                self.action_dialog = None;
                                if self.view.project_id.as_deref() == Some(project_id.as_str()) {
                                    self.new_view(ctx, None, None);
                                }
                                self.refresh_inventory(ctx, true);
                            }
                            Err(error) => dialog.error = Some(error),
                        }
                    } else if let Err(error) = result {
                        self.note = Some(error);
                    } else {
                        if self.view.project_id.as_deref() == Some(project_id.as_str()) {
                            self.new_view(ctx, None, None);
                        }
                        self.refresh_inventory(ctx, true);
                    }
                }
                Update::TaskShareUpdated(serial, result) => {
                    if let Some(dialog) = &mut self.action_dialog
                        && dialog.id == serial
                        && let ActionBody::TaskShare { settings, .. } = &mut dialog.body
                    {
                        dialog.pending = false;
                        dialog.status = None;
                        match result {
                            Ok(updated) => *settings = Some(updated),
                            Err(error) => dialog.error = Some(error),
                        }
                    }
                }
                Update::ConversationUpdated(serial, archiving, result) => {
                    self.action_pending = false;
                    let dialog = self
                        .action_dialog
                        .as_mut()
                        .filter(|dialog| dialog.id == serial);
                    match result {
                        Ok(conv) => {
                            if dialog.is_some() {
                                self.action_dialog = None;
                            }
                            if self.view.id.as_deref() == Some(conv.id.as_str()) {
                                self.view.title = Some(conv.title.clone());
                                self.view.session = Some(conv.clone());
                                if archiving {
                                    self.new_view(
                                        ctx,
                                        Some(conv.cwd.clone()),
                                        Some(conv.project_id.clone()),
                                    );
                                }
                            }
                            if conv.archived {
                                self.attention.retain(|entry| entry.conversation_id != conv.id);
                            }
                            if let Some(row) =
                                self.conversations.iter_mut().find(|row| row.id == conv.id)
                            {
                                *row = conv;
                            } else {
                                self.conversations.push(conv);
                            }
                            self.refresh_inventory(ctx, true);
                        }
                        Err(error) => match dialog {
                            Some(dialog) => {
                                dialog.pending = false;
                                dialog.error = Some(error);
                            }
                            None => self.note = Some(error),
                        },
                    }
                }
                Update::ConversationDeleted(serial, conv_id, result) => {
                    self.action_pending = false;
                    let dialog = self
                        .action_dialog
                        .as_mut()
                        .filter(|dialog| dialog.id == serial);
                    match result {
                        Ok(()) => {
                            if dialog.is_some() {
                                self.action_dialog = None;
                            }
                            if self.view.id.as_deref() == Some(conv_id.as_str()) {
                                self.new_view(ctx, None, self.view.project_id.clone());
                            }
                            self.conversations.retain(|conv| conv.id != conv_id);
                            self.attention.retain(|entry| entry.conversation_id != conv_id);
                            let workspace = self.model_catalog_scope();
                            self.local_conversations.retain(|_, local| {
                                local.scope != workspace
                                    || local.view.id.as_deref() != Some(conv_id.as_str())
                            });
                            let scope = self.conversation_layout_scope();
                            self.conversation_preferences.forget_layout(&scope, &conv_id);
                            self.files.forget_conversation(&conv_id);
                            self.refresh_inventory(ctx, true);
                        }
                        Err(error) => match dialog {
                            Some(dialog) => {
                                dialog.pending = false;
                                dialog.error = Some(error);
                            }
                            None => self.note = Some(error),
                        },
                    }
                }
                Update::CliImportScanned(serial, provider, result) => {
                    if let Some(state) = &mut self.cli_import
                        && state.serial == serial
                        && state.provider == provider
                    {
                        state.scanning = false;
                        match result {
                            Ok(scan) => {
                                state.candidates = scan.candidates;
                                state.warning = scan.warning;
                                state.error = None;
                                state.selected.clear();
                            }
                            Err(error) => {
                                state.candidates.clear();
                                state.error = Some(error);
                            }
                        }
                    }
                }
                Update::CliImportCompleted(serial, result) => {
                    let mut rescan = None;
                    if let Some(state) = &mut self.cli_import
                        && state.serial == serial
                    {
                        state.importing = false;
                        match result {
                            Ok(report) => {
                                let imported_any = !report.imported.is_empty();
                                state.selected.clear();
                                state.report = Some(report);
                                state.error = None;
                                if imported_any {
                                    rescan = Some(state.provider);
                                }
                            }
                            Err(error) => state.error = Some(error),
                        }
                    }
                    if let Some(provider) = rescan {
                        self.refresh_inventory(ctx, true);
                        self.scan_cli_import(ctx, provider);
                    }
                }
                Update::Quota(provider, id, result) => {
                    self.usage_cache
                        .complete(|usage| usage.quota_mut(provider), id, result);
                }
                Update::SearchResults(serial, result)
                    if serial == self.conversation_search.serial =>
                {
                    self.conversation_search.pending = false;
                    match result {
                        Ok(mut response) => {
                            if self.sidebar_archived {
                                response.hits.retain(|hit| hit.conversation.archived);
                            }
                            self.conversation_search.hits = response.hits;
                            self.conversation_search.error = None;
                        }
                        Err(error) => self.conversation_search.error = Some(error),
                    }
                }
                Update::TokenUsage(id, report) => {
                    self.usage_cache
                        .complete(|usage| &mut usage.tokens, id, report);
                }
                Update::CodexQuotaReset(result) => {
                    let reset = &mut self.codex_quota_reset;
                    reset.pending = false;
                    match result {
                        Ok(outcome) => {
                            reset.request = None;
                            reset.message = Some(outcome.message());
                            let entry = self.usage_cache.current_mut().quota_mut(Provider::Codex);
                            if let Some(quota) = &mut entry.value {
                                quota.reset_credits = None;
                                self.usage_cache.dirty = true;
                            }
                            self.load_quota(ctx, Provider::Codex, true);
                        }
                        Err(error) => reset.error = Some(error),
                    }
                }
                Update::Transcript(serial, result, refresh, unread_reply)
                    if serial == self.history_serial =>
                {
                    let reply_arrived_while_loading = self
                        .active_attention()
                        .and_then(|entry| entry.unread_reply.as_ref())
                        .is_some_and(|current| Some(current) != unread_reply.as_ref());
                    self.view.history_loading = false;
                    match result {
                        Ok(HistoryRead {
                            conversation,
                            transcript,
                            active,
                            snapshot_serial,
                            first_message,
                        }) => {
                            self.view.history_request_warning = None;
                            let previous_permission = self.view.permission_target();
                            let previous_target = self.view.target_provider;
                            let changed_identity =
                                self.view.adopt_conversation(&conversation, active.as_ref());
                            if changed_identity
                                && self.view.outgoing.is_empty()
                                && !self.view.pending()
                            {
                                self.restore_outgoing(ctx);
                            }
                            if snapshot_serial == self.snapshot_serial
                                && !self.view.pending()
                                && let Some(run) = active
                                && run.conversation_id == conversation.id
                                && self.view.last_finished.as_ref() != Some(&run.id)
                                && self.view.track_run(&run)
                            {
                                self.reset_snapshot_poll();
                            }
                            if !self.view.busy()
                                && (changed_identity
                                    || conversation.named
                                    || self.view.title.is_none())
                            {
                                self.view.title = Some(conversation.title.clone());
                            }
                            if let Some(mut history) = transcript {
                                if history.messages.is_empty()
                                    && history.revision.is_none()
                                    && (history.warning.is_some() || self.view.busy())
                                {
                                    self.view.history_request_warning = history.warning;
                                } else {
                                    if let Some(remote) = &self.remote {
                                        remote.remember_history(&conversation.id, &history);
                                    }
                                    history.messages.drain(..first_message);
                                    self.apply_history(history, refresh, unread_reply);
                                }
                            }
                            self.view.session = Some(conversation);
                            let target = self.view.permission_target();
                            if changed_identity
                                || previous_permission.conversation_id != target.conversation_id
                                || previous_permission.run_id != target.run_id
                                || previous_target != self.view.target_provider
                            {
                                self.restore_permission_mode(ctx);
                            }
                            if previous_target != self.view.target_provider {
                                self.load_models(ctx, self.view.target_provider, false);
                            }
                        }
                        Err(problem) => {
                            if problem.discard_cached {
                                self.discard_cached_history(problem.message);
                            } else {
                                self.view.history_request_warning = Some(problem.message);
                            }
                        }
                    }
                    if reply_arrived_while_loading && !self.view.busy() {
                        self.read_history(ctx, true);
                    }
                }
                Update::AgentDetail(request, result) => {
                    if let Some(inspection) = &mut self.view.agent_inspection {
                        inspection.receive(request, result);
                    }
                }
                _ => {}
            }
        }
        let remote = self.remote.is_some();
        let activity_interval = if remote { 1_500 } else { 400 };
        if !self.activity_pending && self.last_runs.elapsed() >= Duration::from_millis(activity_interval)
        {
            self.last_runs = Instant::now();
            if let Some(remote) = self.remote.clone() {
                self.activity_pending = true;
                let snapshot_serial = self.snapshot_serial;
                let read_revision = self.attention_read_revision;
                self.background(ctx, move |_| {
                    Update::Activity(snapshot_serial, read_revision, remote.activity())
                });
            } else {
                self.apply_activity(ctx, self.service.activity());
            }
        }
        if let Some(id) = self.view.run.clone() {
            if let Some(remote) = self.remote.clone() {
                if !self.snapshot_pending
                    && !self.run_command_pending
                    && self.last_snapshot.elapsed() >= Duration::from_millis(600)
                {
                    self.last_snapshot = Instant::now();
                    self.snapshot_pending = true;
                    let serial = self.snapshot_serial;
                    self.background(ctx, move |_| {
                        let result = remote.snapshot(&id);
                        Update::Snapshot(serial, id, result)
                    });
                }
            } else {
                match self.service.run(&id) {
                    Ok(run) => {
                        self.apply_snapshot(ctx, &id, run.snapshot());
                    }
                    Err(problem) => self.recover_missing_run(ctx, id, &problem),
                }
            }
        }
        if let Some(pending) = self.login_pending.clone()
            && !self.login_poll_in_flight
            && self.last_login_poll.elapsed() >= Duration::from_millis(1200)
        {
            self.login_poll_in_flight = true;
            self.last_login_poll = Instant::now();
            self.background(ctx, move |_| {
                Update::LoginPolled(account::poll_native_login(&pending))
            });
        }
        if let Some(pending) = self.pending_remote_pairing.clone()
            && !self.pairing_poll_in_flight
            && self.last_pairing_poll.elapsed() >= Duration::from_millis(1200)
        {
            self.pairing_poll_in_flight = true;
            self.last_pairing_poll = Instant::now();
            self.background(ctx, move |_| {
                let result = RemoteClient::poll_pairing(&pending);
                Update::PairingPolled(pending.request_id, result)
            });
        }
        if self
            .last_account_refresh
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(30))
        {
            self.refresh_account_info(ctx);
        }
        let interval = if self.view.busy()
            || self.pair_dialog
            || self.login_pending.is_some()
            || self.pending_remote_pairing.is_some()
        {
            120
        } else {
            400
        };
        self.sync_and_poll_team_workspace(ctx);
        self.maybe_bind_selected_team(ctx);
        ctx.request_repaint_after(Duration::from_millis(interval));
    }

    fn recover_missing_run(&mut self, ctx: &egui::Context, id: String, detail: &str) {
        self.snapshot_error = None;
        self.view.mark_missing_run(&id, detail);
        if self.view.detached_attention_reply.as_ref() == Some(&id) {
            self.view.unavailable_attention_reply = Some(id.clone());
        }
        self.view.last_finished = Some(id);
        self.view.run = None;
        self.view.run_provider = None;
        self.view.run_model = None;
        self.view.snapshot = None;
        self.view.stopping = false;
        if self.view.id.is_some() {
            // The run snapshot can expire independently of its saved conversation.
            self.read_history(ctx, true);
        } else if !detail.is_empty() {
            self.note = Some(detail.to_owned());
        }
    }

    pub(super) fn apply_activity(&mut self, ctx: &egui::Context, activity: Activity) {
        let scope = self.model_catalog_scope();
        for run in activity.running.iter().chain(&activity.finished) {
            self.conversation_preferences.associate_session(&scope, run);
            if let Some((provider, options)) = self.view.observe_local_submission(run) {
                let key = OutgoingConversation::for_run(scope.clone(), run);
                self.conversation_preferences
                    .remember_submission(&key, provider, &options);
                self.reset_snapshot_poll();
            }
            for local in self
                .local_conversations
                .values_mut()
                .filter(|local| local.scope == scope)
            {
                if let Some((provider, options)) = local.view.observe_local_submission(run) {
                    let key = OutgoingConversation::for_run(scope.clone(), run);
                    self.conversation_preferences
                        .remember_submission(&key, provider, &options);
                }
            }
        }
        let previous_reply = self
            .active_attention()
            .and_then(|entry| entry.unread_reply.clone());
        self.attention = activity.attention;
        for read in self.attention_reads.iter().filter(|read| read.scope == scope) {
            read.hide_markers(&mut self.attention);
        }
        self.flush_attention_reads(ctx);
        let window_focused =
            ctx.input(|input| input.focused && input.viewport().minimized != Some(true));
        let conversation_visible = window_focused
            && self.settings_page.is_none()
            && !self.scheduled_tasks.open
            && !self.teams_page.open
            && !self.pair_dialog
            && !self.quota_dialog
            && !self.privacy_dialog;
        let view = &self.view;
        self.notifications.process_attention(
            self.notification_settings,
            self.language,
            window_focused,
            &self.attention,
            |entry| conversation_visible && Self::matches_attention_view(view, entry),
        );
        if conversation_visible {
            self.notifications.dismiss_for_focused_session(|target| {
                if !target.conversation_id.is_empty() {
                    view.id.as_deref() == Some(target.conversation_id.as_str())
                } else {
                    !target.run_id.is_empty()
                        && [
                            view.run.as_deref(),
                            view.last_finished.as_deref(),
                            view.attention_run.as_deref(),
                        ]
                        .into_iter()
                        .any(|id| id == Some(target.run_id.as_str()))
                }
            });
        }
        let new_reply = self
            .active_attention()
            .and_then(|entry| entry.unread_reply.as_ref());
        let refresh_reply = new_reply.is_some()
            && new_reply != previous_reply.as_ref()
            && new_reply != self.view.history_attention_reply.as_ref()
            && self
                .view
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| Some(&snapshot.run.id) != new_reply);
        let active = self
            .view
            .activity_run(&activity.running, &activity.finished)
            .cloned();
        let recovered = (!self.view.busy() && active.is_none())
            .then(|| {
                activity
                    .running
                    .iter()
                    .chain(&activity.finished)
                    .find(|run| {
                        run.client_message_id.is_some_and(|id| {
                            self.view.outgoing.iter().any(|message| {
                                message.id == id
                                    && !message.follow_up
                                    && !message.accepted
                                    && message
                                        .failure
                                        .as_ref()
                                        .is_some_and(|failure| failure.unconfirmed)
                            })
                        })
                    })
            })
            .flatten()
            .cloned();
        let has_new_conversation = activity.running.iter().any(|run| {
            !run.conversation_id.is_empty()
                && !self.running.iter().any(|previous| previous.id == run.id)
                && !self.conversations.iter().any(|conv| conv.id == run.conversation_id)
        });
        self.running = activity.running;
        let latest = activity.finished.first().map(|run| run.id.clone());
        let inventory_changed = (latest.is_some() && self.recent_run != latest)
            || self.title_revision != activity.title_revision;
        if has_new_conversation || (!self.workspace_loading && inventory_changed) {
            self.recent_run = latest;
            self.title_revision = activity.title_revision;
            self.refresh_inventory(ctx, has_new_conversation);
        }
        if let Some(run) = active.or(recovered) {
            let previous_snapshot = self.view.snapshot.is_some();
            if self.view.track_run(&run) {
                self.reset_snapshot_poll();
                if previous_snapshot {
                    self.read_history(ctx, true);
                }
            }
        } else if !self.view.busy() && self.view.id.is_some() {
            if let Some(run) = activity
                .finished
                .iter()
                .find(|run| self.view.matches_run(run))
                && self.view.last_finished.as_ref() != Some(&run.id)
            {
                self.view.last_finished = Some(run.id.clone());
                self.read_history(ctx, true);
            } else if refresh_reply && !self.view.history_loading {
                self.read_history(ctx, true);
            }
        }
    }

    pub(super) fn apply_snapshot(&mut self, ctx: &egui::Context, id: &str, snapshot: Snapshot) {
        if self.view.run.as_deref() != Some(id) || snapshot.run.id != id {
            return;
        }
        let scope = self.model_catalog_scope();
        self.conversation_preferences
            .associate_session(&scope, &snapshot.run);
        self.view.context_report = None;
        if self.view.id.is_none() && !snapshot.run.conversation_id.is_empty() {
            self.view.id = Some(snapshot.run.conversation_id.clone());
        }
        if !snapshot.run.project_id.is_empty() {
            self.view.project_id = Some(snapshot.run.project_id.clone());
        }
        self.view.provider = snapshot.run.provider;
        self.view.run_provider = Some(snapshot.run.provider);
        self.view.run_model.clone_from(&snapshot.run.model);
        self.view.title = Some(snapshot.run.title.clone());
        let finished = snapshot.status != Status::Running;
        self.view.finished_turn_elapsed_ms = None;
        self.view.snapshot = Some(snapshot);
        self.view.reconcile_outgoing();
        if finished {
            self.view.last_finished = Some(id.to_owned());
            self.view.run = None;
            self.view.stopping = false;
            if self.remote.is_some() {
                self.running.retain(|run| run.id != id);
                self.last_runs = Instant::now() - Duration::from_secs(2);
            } else {
                self.running = self.service.running();
            }
            if let Some(run) = self.running.iter().find(|run| self.view.matches_run(run))
                && self.view.track_run(run)
            {
                self.reset_snapshot_poll();
            }
            self.read_history(ctx, true);
            self.refresh_inventory(ctx, false);
            if self.git.is_open() || self.tree.is_open() {
                self.refresh_git(ctx);
                self.tree.refresh();
            }
        }
    }
}
