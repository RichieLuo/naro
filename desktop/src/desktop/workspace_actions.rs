use super::*;

impl Desktop {
    pub(super) fn workspace(&self) -> Workspace {
        match &self.remote {
            Some(remote) => Workspace::Remote(remote.clone()),
            None => Workspace::Local(self.service.clone()),
        }
    }

    pub(super) fn background(
        &self,
        ctx: &egui::Context,
        f: impl FnOnce(Workspace) -> Update + Send + 'static,
    ) {
        let outbox = self.outbox.clone();
        let ctx = ctx.clone();
        let workspace = self.workspace();
        let epoch = self.workspace_epoch;
        std::thread::spawn(move || {
            let _ = outbox.send((epoch, f(workspace)));
            ctx.request_repaint();
        });
    }

    pub(super) fn start_relay_login(&mut self, ctx: &egui::Context, provider: &str) {
        let relay_url = self.relay_url.trim().to_owned();
        if relay_url.is_empty() {
            self.relay_note = Some("请先填写中继服务器 HTTPS 地址".into());
            return;
        }
        self.relay_note = None;
        self.login_pending = None;
        let provider = provider.to_owned();
        self.background(ctx, move |_| {
            Update::LoginStarted(account::start_native_login(&relay_url, &provider))
        });
    }

    pub(super) fn refresh_account_info(&mut self, ctx: &egui::Context) {
        self.last_account_refresh = Some(Instant::now());
        let Some(acct) = self.gateway.remote_account() else {
            self.account_info = None;
            return;
        };
        if self.account_loading.as_ref() == Some(&acct.session_token) {
            return;
        }
        self.account_loading = Some(acct.session_token.clone());
        self.account_error = None;
        self.background(ctx, move |_| {
            let result = account::fetch_account_info(&acct.relay_url, &acct.session_token);
            Update::AccountLoaded(acct.session_token, result)
        });
    }

    pub(super) fn ensure_providers_loaded(&mut self, ctx: &egui::Context, relay_url: &str) {
        if self.providers_relay_url.as_deref() == Some(relay_url)
            && (self.providers_loading
                || self.configured_providers.is_some()
                || self.providers_error.is_some())
        {
            return;
        }
        let target = relay_url.to_owned();
        self.providers_relay_url = Some(target.clone());
        self.configured_providers = None;
        self.providers_loading = true;
        self.providers_error = None;
        self.background(ctx, move |_| {
            let res = account::fetch_providers(&target);
            Update::ProvidersLoaded(target, res)
        });
    }

    pub(super) fn open_privacy_dialog(&mut self, ctx: &egui::Context) {
        self.privacy_dialog = true;
        self.privacy_error = None;
        let relay_url = self
            .gateway
            .remote_account()
            .map(|a| a.relay_url)
            .unwrap_or_else(|| self.relay_url.trim().to_owned());
        if !relay_url.is_empty() {
            self.background(ctx, move |_| {
                Update::PrivacyLoaded(account::fetch_privacy(&relay_url))
            });
        }
    }

    pub(super) fn logout_cloud_account(&mut self, ctx: &egui::Context) {
        if let Some(acct) = self.gateway.remote_account() {
            let relay_url = acct.relay_url.clone();
            let token = acct.session_token.clone();
            std::thread::spawn(move || account::logout_relay(&relay_url, &token));
        }
        self.gateway.unbind_remote_account();
        self.usage_cache.forget_remote();
        self.account_info = None;
        self.account_loading = None;
        self.account_error = None;
        self.providers_relay_url = None;
        self.configured_providers = None;
        self.providers_loading = false;
        self.providers_error = None;
        self.login_pending = None;
        self.pending_remote_pairing = None;
        self.target_device_pending = false;
        self.target_device_error = None;
        self.pairing_qr = None;
        self.reference_picker = None;
        self.reference_opening = None;
        self.reference_takeover_pending = false;
        self.view.reference_to_open = None;
        if self.remote.is_some() {
            self.return_to_local(ctx);
        }
        self.inactive_devices.clear();
        self.shared_computers.clear();
    }

    pub(super) fn delete_cloud_account(&mut self, ctx: &egui::Context) {
        let Some(acct) = self.gateway.remote_account() else {
            return;
        };
        if self.delete_account_pending {
            return;
        }
        self.delete_account_pending = true;
        self.delete_account_error = None;
        self.background(ctx, move |_| {
            Update::AccountDeleted(account::delete_cloud_account(
                &acct.relay_url,
                &acct.session_token,
            ))
        });
    }

    pub(super) fn connect_device_by_invite(&mut self, ctx: &egui::Context) {
        if !self.can_switch_workspace() {
            return;
        }
        let Some(acct) = self.gateway.remote_account() else {
            self.target_device_error = Some("请先登录 Naro 账号后再连接其他电脑".into());
            return;
        };
        self.target_device_pending = true;
        self.target_device_error = None;
        self.pending_remote_pairing = None;
        let invite = self.target_device_url.clone();
        let client_name = self.gateway.device_name().to_owned();
        self.background(ctx, move |_| {
            let result = RemoteClient::start_pairing(
                &invite,
                &acct.relay_url,
                &acct.session_token,
                &client_name,
            );
            Update::PairingStarted(acct.session_token, result)
        });
    }

    pub(super) fn connect_known_device(&mut self, ctx: &egui::Context, device_url: String) {
        if !self.can_switch_workspace() {
            return;
        }
        let Some(acct) = self.gateway.remote_account() else {
            self.target_device_error = Some("请先登录 Naro 账号".into());
            return;
        };
        let relay_url = crate::web::normalize_relay_url(&acct.relay_url).ok();
        let device_url = match crate::web::device_url(&device_url) {
            Ok(url) if relay_url.as_deref() == Some(url.origin().ascii_serialization().as_str()) => {
                url.to_string()
            }
            Ok(_) => {
                self.target_device_error = Some("请先登录目标电脑所属中继的 Naro 账号。".into());
                return;
            }
            Err(error) => {
                self.target_device_error = Some(error);
                return;
            }
        };
        if let Some((remote, _)) = self.inactive_devices.get(&device_url)
            && remote.owned()
        {
            self.finish_device_connection(ctx, remote.clone());
            return;
        }
        let token = acct.session_token;
        self.target_device_pending = true;
        self.target_device_error = None;
        let client_id = self
            .shared_computers
            .get(&device_url)
            .map(|device| device.client_id.clone())
            .or_else(|| account::saved_client_id(&device_url));
        if let Some(client_id) = client_id {
            self.background(ctx, move |_| {
                let result = RemoteClient::reconnect_authorized(&device_url, &token, &client_id);
                Update::Connected(token, result)
            });
        } else {
            let client_name = self.gateway.device_name().to_owned();
            self.background(ctx, move |_| {
                let result = RemoteClient::start_direct_pairing(&device_url, &token, &client_name);
                Update::PairingStarted(token, result)
            });
        }
    }

    pub(super) fn return_to_local(&mut self, ctx: &egui::Context) {
        if !self.can_switch_workspace() {
            return;
        }
        self.remember_conversation_layout();
        if let Some(saved) = self.local_view.take()
            && let Some(remote) = self.remote.take()
        {
            let inactive = self.replace_view(saved);
            self.inactive_devices
                .insert(remote.address().to_owned(), (remote, inactive));
            self.target_device_error = None;
            self.reload_workspace(ctx);
        }
    }

    pub(super) fn can_switch_workspace(&self) -> bool {
        !self.target_device_pending
            && self.pending_remote_pairing.is_none()
            && !self.delete_account_pending
            && !self.view.pending()
            && !self.run_command_pending
            && !self.action_pending
            && !self.codex_quota_reset.pending
            && !self.reference_takeover_pending
            && self.collaborations.writing.is_empty()
    }

    pub(super) fn can_navigate_in_workspace(&self) -> bool {
        self.remote.is_none() || !self.run_command_pending
    }

    pub(super) fn finish_device_connection(&mut self, ctx: &egui::Context, remote: RemoteClient) {
        self.target_device_url.clear();
        self.target_device_error = None;
        let address = remote.address().to_owned();
        if let Some(acct) = self.gateway.remote_account()
            && let Some(client_id) = remote.client_id()
        {
            if remote.owned() {
                account::save_client_id(&address, client_id);
                if self.shared_computers.remove(&address).is_some() {
                    account::save_shared_computers(&acct, &self.shared_computers);
                }
            } else {
                if let Some(info) = &mut self.account_info {
                    info.devices.retain(|device| device.device_url != address);
                }
                let device = account::SharedComputer {
                    name: remote.name().to_owned(),
                    client_id: client_id.to_owned(),
                };
                if self.shared_computers.get(&address) != Some(&device) {
                    self.shared_computers.insert(address.clone(), device);
                    account::save_shared_computers(&acct, &self.shared_computers);
                }
            }
        }
        let new_view = |app: &Self| {
            let mut view = View::new_draft(Provider::Codex, app.new_session_defaults.get(&address));
            if let Some(catalog) = app.model_catalogs
                .entry(&remote.model_catalog_scope(), view.target_provider)
                .and_then(|entry| entry.catalog.as_ref())
            {
                view.select_initial_model(catalog);
            }
            SavedView {
                view,
                folder: PathBuf::new(),
                model_preferences: HashMap::new(),
                inventory: WorkspaceInventory::default(),
            }
        };
        if self.can_switch_workspace() {
            self.remember_conversation_layout();
            let saved = self
                .inactive_devices
                .remove(&address)
                // A fresh pairing must not inherit the previous pairing's cached view.
                .filter(|(previous, _)| previous.usage_scope() == remote.usage_scope())
                .map_or_else(|| new_view(self), |(_, saved)| saved);
            let inactive = self.replace_view(saved);
            if let Some(previous) = self.remote.replace(remote) {
                self.inactive_devices.insert(
                    previous.address().to_owned(),
                    (previous, inactive),
                );
            } else {
                self.local_view = Some(inactive);
            }
            self.reload_workspace(ctx);
        } else {
            // Pairing can finish while the current workspace is handling a new action.
            if !self.inactive_devices.contains_key(&address) {
                let saved = new_view(self);
                self.inactive_devices.insert(address, (remote, saved));
            }
        }
    }

    pub(super) fn replace_view(&mut self, mut saved: SavedView) -> SavedView {
        // A workspace switch must never park authorization or private helper answers for replay.
        self.view.helper_authorization = collaboration::Draft::default();
        self.view.helper_forms = ui::HelperForms::default();
        saved.view.helper_authorization = collaboration::Draft::default();
        saved.view.helper_forms = ui::HelperForms::default();
        saved.inventory.swap_with(
            &mut self.projects,
            &mut self.conversations,
            &mut self.workspace_projects_loaded,
            &mut self.workspace_archive_loaded,
        );
        SavedView {
            view: std::mem::replace(&mut self.view, saved.view),
            folder: std::mem::replace(&mut self.folder, saved.folder),
            model_preferences: std::mem::replace(
                &mut self.model_preferences,
                saved.model_preferences,
            ),
            inventory: saved.inventory,
        }
    }

    pub(super) fn reload_workspace(&mut self, ctx: &egui::Context) {
        self.workspace_epoch += 1;
        self.notifications.reset_workspace();
        self.collaborations = collaboration::Collaborations::default();
        self.view.helper_authorization = collaboration::Draft::default();
        self.view.helper_forms = ui::HelperForms::default();
        self.catalog_epoch += 1;
        self.begin_navigation();
        // replace_view has already restored this device's last successful inventory.
        // Keep it visible while refresh_inventory revalidates it in the background.
        self.workspace_loading = false;
        self.workspace_manual_refresh = false;
        self.workspace_error = None;
        self.available_engines = if self.remote.is_none() {
            Some(engine::available_providers())
        } else {
            None
        };
        let scope = self.model_catalog_scope();
        self.model_catalogs.activate(&scope);
        self.models = self.model_catalogs.catalogs(&scope);
        self.running.clear();
        self.attention.clear();
        self.recent_run = None;
        self.title_revision = 0;
        self.activity_pending = false;
        self.last_runs = Instant::now() - Duration::from_secs(2);
        self.remote_error = None;
        self.run_command_pending = false;
        self.search.clear();
        self.sidebar_archived = false;
        self.conversation_search = ConversationSearch::default();
        self.cli_import = None;
        self.action_dialog = None;
        self.action_pending = false;
        self.quota_dialog = false;
        self.usage_cache
            .activate(self.remote.as_ref().map(RemoteClient::usage_scope));
        self.codex_quota_reset = CodexQuotaReset::default();
        self.pair_dialog = false;
        self.pairing_qr = None;
        self.files = files::FileViewer::default();
        self.tree = file_tree::FileTree::default();
        self.git.reset_for_workspace();
        self.thumbnails = thumbnails::Thumbnails::default();
        self.markdown = egui_commonmark::CommonMarkCache::default();
        #[cfg(not(target_os = "macos"))]
        {
            self.attachment_picker = None;
        }
        self.note = None;
        self.restore_permission_mode(ctx);
        self.refresh_inventory(ctx, false);
        self.warm_models(ctx);
        if self.view.run.is_none() {
            self.read_history(ctx, self.view.snapshot.is_some());
        }
    }

    pub(super) fn refresh_inventory(&mut self, ctx: &egui::Context, force: bool) {
        if self.workspace_loading && !force {
            return;
        }
        self.catalog_epoch += 1;
        let epoch = self.catalog_epoch;
        let include_archived = self.sidebar_archived;
        self.workspace_loading = true;
        self.workspace_manual_refresh = false;
        self.workspace_error = None;
        self.background(ctx, move |workspace| {
            Update::Workspace(
                epoch,
                include_archived,
                workspace.workspace_snapshot(include_archived),
            )
        });
    }

    pub(super) fn workspace_list_loaded(&self) -> bool {
        if self.sidebar_archived {
            self.workspace_archive_loaded
        } else {
            self.workspace_projects_loaded
        }
    }

    pub(super) fn submit_create_project(
        &mut self,
        ctx: &egui::Context,
        name: String,
        roots: Vec<PathBuf>,
    ) {
        let Some(dialog) = &mut self.action_dialog else {
            return;
        };
        if self.action_pending {
            return;
        }
        dialog.pending = true;
        dialog.error = None;
        self.action_pending = true;
        let serial = dialog.id;
        self.background(ctx, move |workspace| {
            Update::ProjectAdded(serial, workspace.create_project(&name, &roots))
        });
    }

    pub(super) fn open_cli_import(&mut self, ctx: &egui::Context) {
        if self.remote.is_some() {
            return;
        }
        let available = self.available_engines();
        let provider = if available.contains(&self.view.target_provider) {
            self.view.target_provider
        } else {
            available.first().copied().unwrap_or(self.view.target_provider)
        };
        let state = self.cli_import.get_or_insert_with(CliImportState::default);
        state.provider = provider;
        state.report = None;
        state.error = None;
        if !available.is_empty() {
            self.scan_cli_import(ctx, provider);
        }
    }

    pub(super) fn scan_cli_import(&mut self, ctx: &egui::Context, provider: Provider) {
        if self.remote.is_some() {
            return;
        }
        let Some(state) = &mut self.cli_import else {
            return;
        };
        state.provider = provider;
        state.serial += 1;
        let serial = state.serial;
        state.scanning = true;
        state.error = None;
        state.warning = None;
        state.candidates.clear();
        state.selected.clear();
        self.background(ctx, move |workspace| {
            Update::CliImportScanned(serial, provider, workspace.scan_cli_sessions(provider))
        });
    }

    pub(super) fn run_cli_import(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.cli_import else {
            return;
        };
        if state.importing || state.scanning {
            return;
        }
        let chosen: Vec<CliImportCandidate> = state
            .candidates
            .iter()
            .filter(|c| !c.already_imported && state.selected.contains(&c.native_session_id))
            .cloned()
            .collect();
        if chosen.is_empty() {
            return;
        }
        state.importing = true;
        state.error = None;
        let serial = state.serial;
        self.background(ctx, move |workspace| {
            Update::CliImportCompleted(serial, workspace.import_cli_sessions(&chosen))
        });
    }

    pub(super) fn model_catalog_scope(&self) -> ModelCatalogScope {
        self.remote
            .as_ref()
            .map_or(ModelCatalogScope::Local, RemoteClient::model_catalog_scope)
    }

    pub(super) fn sidebar_pinned(&self, kind: SidebarPin, id: &str, saved: bool) -> bool {
        self.pending_pins
            .iter()
            .find(|(target, _)| {
                target.kind == kind && target.id == id && target.scope == self.model_catalog_scope()
            })
            .map_or(saved, |(_, change)| change.pinned)
    }

    pub(super) fn set_sidebar_pin(
        &mut self,
        ctx: &egui::Context,
        kind: SidebarPin,
        id: String,
        pinned: bool,
    ) {
        let target = SidebarPinTarget {
            scope: self.model_catalog_scope(),
            kind,
            id,
        };
        if let Some(change) = self.pending_pins.get_mut(&target) {
            change.pinned = pinned;
            return;
        }
        let workspace = self.workspace();
        self.pending_pins
            .insert(target.clone(), PendingSidebarPin { pinned, workspace });
        self.save_sidebar_pin(ctx, target);
    }

    fn save_sidebar_pin(&self, ctx: &egui::Context, target: SidebarPinTarget) {
        let change = &self.pending_pins[&target];
        let pinned = change.pinned;
        let workspace = change.workspace.clone();
        self.background(ctx, move |_| {
            let result = match target.kind {
                SidebarPin::Project => workspace
                    .update_project(&target.id, &ProjectPatch {
                        pinned: Some(pinned),
                        ..Default::default()
                    })
                    .map(|project| project.pinned),
                SidebarPin::Conversation => workspace
                    .update_conversation(&target.id, &ConversationPatch {
                        pinned: Some(pinned),
                        ..Default::default()
                    })
                    .map(|conversation| conversation.pinned),
            };
            Update::SidebarPinSaved(target, pinned, result)
        });
    }

    pub(super) fn finish_sidebar_pin(
        &mut self,
        ctx: &egui::Context,
        target: SidebarPinTarget,
        sent: bool,
        result: Result<bool, String>,
    ) {
        let Some(change) = self.pending_pins.get(&target) else {
            return;
        };
        let superseded = change.pinned != sent;
        let active = target.scope == self.model_catalog_scope();
        if active && let Ok(pinned) = &result {
            match target.kind {
                SidebarPin::Project => {
                    if let Some(project) = self.projects.iter_mut().find(|project| project.id == target.id) {
                        project.pinned = *pinned;
                    }
                }
                SidebarPin::Conversation => {
                    if let Some(row) = self.conversations.iter_mut().find(|row| row.id == target.id) {
                        row.pinned = *pinned;
                    }
                    if let Some(row) = self.view.session.as_mut().filter(|row| row.id == target.id) {
                        row.pinned = *pinned;
                    }
                }
            }
        }
        if superseded {
            self.save_sidebar_pin(ctx, target);
            return;
        }
        self.pending_pins.remove(&target);
        if active {
            if result.is_err() {
                self.note = Some("置顶操作失败".into());
            }
            // Another client may have changed the pin while the PATCH response was in flight.
            self.refresh_inventory(ctx, true);
        }
    }

    pub(super) fn model_catalog_entry(&self, provider: Provider) -> Option<&CachedModelCatalog> {
        self.model_catalogs
            .entry(&self.model_catalog_scope(), provider)
    }

    pub(super) fn warm_models(&mut self, ctx: &egui::Context) {
        for provider in Provider::ALL {
            self.load_models(ctx, provider, false);
        }
    }

    pub(super) fn load_models(&mut self, ctx: &egui::Context, provider: Provider, manual: bool) {
        self.load_models_in_scope(ctx, self.model_catalog_scope(), provider, manual);
    }

    pub(super) fn load_local_models(&mut self, ctx: &egui::Context, provider: Provider, manual: bool) {
        self.load_models_in_scope(ctx, ModelCatalogScope::Local, provider, manual);
    }

    fn load_models_in_scope(
        &mut self,
        ctx: &egui::Context,
        scope: ModelCatalogScope,
        provider: Provider,
        manual: bool,
    ) {
        let Some(id) = self.model_catalogs.start(&scope, provider, manual) else {
            return;
        };
        let local = (scope == ModelCatalogScope::Local).then(|| self.service.clone());
        // Even automatic validation must bypass the service's indefinite cache, but
        // only once per launch/scope. Panels, focus and session changes are no-ops.
        self.background(ctx, move |workspace| {
            let workspace = local.map_or(workspace, Workspace::Local);
            Update::Models(scope, provider, id, workspace.models(provider, true))
        });
    }

    pub(super) fn finish_models(
        &mut self,
        scope: ModelCatalogScope,
        provider: Provider,
        id: uuid::Uuid,
        result: Result<ModelCatalog, String>,
    ) {
        if self.model_catalogs.complete(&scope, provider, id, result) == Some(true)
            && scope == self.model_catalog_scope()
            && let Some(catalog) = self
                .model_catalogs
                .entry(&scope, provider)
                .and_then(|entry| entry.catalog.as_ref())
        {
            // Only a cold first load validates preferences. A background update of an
            // existing list must not override a model/effort the user has just chosen.
            if !self.models.contains_key(&provider) && self.view.target_provider == provider {
                if self.view.selection.model.as_ref().is_some_and(|saved| {
                    !catalog.models.iter().any(|model| &model.id == saved)
                })
                    || self.view.is_new()
                    || self.view.target_provider != self.view.provider
                {
                    self.view.select_initial_model(catalog);
                }
            }
            // Unchanged responses never replace the displayed catalog at all.
            self.models.insert(provider, catalog.clone());
        }
    }

    pub(super) fn load_quota(&mut self, ctx: &egui::Context, provider: Provider, force: bool) {
        if provider == Provider::Codex && self.codex_quota_reset.pending {
            return;
        }
        if let Some(id) = self
            .usage_cache
            .current_mut()
            .quota_mut(provider)
            .start(force)
        {
            self.background(ctx, move |workspace| {
                Update::Quota(provider, id, workspace.quota(provider))
            });
        }
    }

    pub(super) fn load_token_usage(&mut self, ctx: &egui::Context, force: bool) {
        if let Some(id) = self.usage_cache.current_mut().tokens.start(force) {
            self.background(ctx, move |workspace| {
                Update::TokenUsage(id, workspace.token_usage())
            });
        }
    }

    pub(super) fn submit_quota_reset(&mut self, ctx: &egui::Context) {
        if self
            .usage_cache
            .current()
            .quotas
            .get(&Provider::Codex)
            .is_some_and(UsageData::pending)
        {
            return;
        }
        let reset = &mut self.codex_quota_reset;
        if let Some(id) = reset.request
            && !reset.pending
        {
            reset.pending = true;
            reset.error = None;
            self.background(ctx, move |workspace| {
                Update::CodexQuotaReset(workspace.reset_codex_quota(id))
            });
        }
    }

    pub(super) fn open_settings(&mut self) {
        self.scheduled_tasks.open = false;
        self.teams_page.open = false;
        let mut config = settings::task_routing_config()
            .unwrap_or_else(|_| self.routing_config.clone());
        if config.groups.is_empty() {
            config.groups.push(crate::routing::RoutingGroup::default());
        }
        let selected_id = config
            .active_group_id
            .clone()
            .or_else(|| config.groups.first().map(|g| g.id.clone()));
        let timeout_ms = selected_id
            .as_deref()
            .and_then(|id| config.group(id))
            .map(|g| g.classifier.timeout_ms)
            .unwrap_or(crate::routing::DEFAULT_CLASSIFIER_TIMEOUT_MS);
        let mut page = SettingsPage {
            remote_file_access: settings::remote_file_access(),
            remote_git_access: settings::remote_git_access(),
            routing_presets: crate::routing::preset_intents(),
            routing_selected_group_id: selected_id,
            routing_timeout_text: timeout_ms.to_string(),
            routing_config: config,
            ..SettingsPage::default()
        };
        match settings::cli_proxy() {
            Ok(Some(proxy)) => page.proxy_address = proxy.to_string(),
            Ok(None) => {}
            Err(error) => page.proxy_result = Some(Err(error)),
        }
        match settings::cli_paths() {
            Ok(mut paths) => {
                settings::fill_detected_cli_paths(&mut paths);
                page.cli_paths = paths;
            }
            Err(message) => {
                page.cli_path_result = Some(Err(CliPathError {
                    provider: None,
                    message,
                }));
            }
        }
        self.settings_page = Some(page);
    }

    pub(super) fn load_routing_settings(&mut self, ctx: &egui::Context) {
        self.background(ctx, |workspace| {
            Update::RoutingSettings(workspace.routing_settings())
        });
    }

    pub(super) fn open_routing_settings(&mut self, ctx: &egui::Context) {
        let current_effective_gid = self.effective_routing_group().map(|g| g.id.clone());
        self.open_settings();
        if let Some(page) = &mut self.settings_page {
            page.tab = ui::SettingsTab::Session;
            // Pre-select the conversation's effective routing group if any.
            let target_gid = current_effective_gid
                .or_else(|| page.routing_config.active_group_id.clone())
                .or_else(|| page.routing_config.groups.first().map(|g| g.id.clone()));
            if let Some(gid) = target_gid {
                page.routing_selected_group_id = Some(gid.clone());
                if let Some(group) = page.routing_config.group(&gid) {
                    page.routing_timeout_text = group.classifier.timeout_ms.to_string();
                }
            }
        }
        for provider in Provider::ALL {
            self.load_models(ctx, provider, false);
        }
        self.load_routing_settings(ctx);
    }

    pub(super) fn import_routing_group(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self
            .settings_page
            .as_mut()
            .filter(|page| !page.routing_saving)
            .and_then(|page| page.routing_import.as_mut())
        else {
            return;
        };
        if dialog.pending || dialog.json.trim().is_empty() {
            return;
        }
        if dialog.json.len() > crate::routing::MAX_GROUP_IMPORT_BYTES {
            dialog.error = Some("路由组 JSON 不能超过 256 KiB。".into());
            return;
        }
        dialog.pending = true;
        dialog.error = None;
        let json = dialog.json.clone();
        self.background(ctx, move |workspace| {
            Update::RoutingGroupImported(workspace.import_routing_group(&json))
        });
    }

    pub(super) fn save_routing_global(
        &mut self,
        ctx: &egui::Context,
        active_group_id: Option<String>,
    ) {
        if let Some(page) = &mut self.settings_page {
            page.routing_global_error = None;
        }
        self.background(ctx, move |workspace| {
            Update::RoutingGlobalSaved(workspace.set_active_routing_group(active_group_id))
        });
    }

    pub(super) fn upsert_routing_group(
        &mut self,
        ctx: &egui::Context,
        group: crate::routing::RoutingGroup,
    ) {
        let Some(page) = &mut self.settings_page else {
            return;
        };
        page.routing_global_error = None;
        page.routing_group_error = None;
        let custom_intents = Some(page.routing_config.custom_intents.clone());
        page.routing_save_serial = page.routing_save_serial.wrapping_add(1);
        let serial = page.routing_save_serial;
        page.routing_saving = true;
        self.background(ctx, move |workspace| {
            Update::RoutingGroupSaved(
                serial,
                workspace.upsert_routing_group(group, custom_intents),
            )
        });
    }

    pub(super) fn delete_routing_group(&mut self, ctx: &egui::Context, group_id: String) {
        if let Some(page) = &mut self.settings_page {
            page.routing_global_error = None;
        }
        self.background(ctx, move |workspace| {
            Update::RoutingGlobalSaved(workspace.delete_routing_group(&group_id))
        });
    }

    pub(super) fn save_current_routing_group(&mut self, ctx: &egui::Context) {
        let Some(page) = &mut self.settings_page else {
            return;
        };
        let Some(gid) = page.routing_selected_group_id.clone() else {
            return;
        };
        let Some(group) = page
            .routing_config
            .groups
            .iter_mut()
            .find(|g| g.id == gid)
        else {
            return;
        };
        match page.routing_timeout_text.trim().parse::<u64>() {
            Ok(ms) => group.classifier.timeout_ms = ms,
            Err(_) => {
                page.routing_group_error = Some("分类超时请输入有效的毫秒整数。".into());
                return;
            }
        }
        let group_clone = group.clone();
        // Validate ONLY this single group before saving.
        let mut probe = crate::routing::RoutingConfig {
            active_group_id: None,
            groups: vec![group_clone.clone()],
            custom_intents: page.routing_config.custom_intents.clone(),
            ..Default::default()
        };
        if let Err(error) = probe.validate_and_normalize() {
            page.routing_group_error = Some(error);
            return;
        }
        if page.routing_saving {
            page.routing_save_dirty = true;
            return;
        }
        page.routing_save_dirty = false;
        page.routing_group_error = None;
        page.routing_save_serial = page.routing_save_serial.wrapping_add(1);
        let serial = page.routing_save_serial;
        page.routing_saving = true;
        let custom_intents = Some(page.routing_config.custom_intents.clone());
        self.background(ctx, move |workspace| {
            Update::RoutingGroupSaved(
                serial,
                workspace.upsert_routing_group(group_clone, custom_intents),
            )
        });
    }

    pub(super) fn save_proxy_settings(&mut self, ctx: &egui::Context) {
        let Some(page) = &mut self.settings_page else {
            return;
        };
        let result = settings::save_cli_proxy(&page.proxy_address);
        let saved = result.is_ok();
        page.proxy_result = Some(result);
        if saved {
            self.refresh_cli_settings(ctx);
        }
    }

    pub(super) fn save_cli_path_settings(&mut self, ctx: &egui::Context) {
        let Some(page) = &mut self.settings_page else {
            return;
        };
        let result = settings::save_cli_paths(&mut page.cli_paths);
        let saved = result.is_ok();
        page.cli_path_result = Some(result);
        if saved {
            self.refresh_cli_settings(ctx);
        }
    }

    pub(super) fn available_engines(&self) -> Vec<Provider> {
        self.available_engines
            .clone()
            .unwrap_or_else(|| Provider::ALL.to_vec())
    }

    pub(super) fn refresh_cli_settings(&mut self, ctx: &egui::Context) {
        self.service.invalidate_cli_catalogs();
        // CLI settings are always local, even when edited while viewing a remote.
        // Dropping request IDs also rejects completions from the old CLI/configuration.
        self.model_catalogs.invalidate(&ModelCatalogScope::Local);
        if self.remote.is_none() {
            self.available_engines = Some(engine::available_providers());
            self.catalog_epoch += 1;
            self.workspace_loading = false;
            self.models.clear();
            self.refresh_inventory(ctx, true);
            self.warm_models(ctx);
        }
    }

    pub(super) fn project_by_id(&self, id: &str) -> Option<&NaroProject> {
        self.projects.iter().find(|project| project.id == id)
    }

    pub(super) fn new_session_model_key(&self) -> &str {
        self.remote.as_ref().map_or("local", RemoteClient::address)
    }

    pub(super) fn initialize_draft(&mut self, provider: Provider) {
        let configured = self.new_session_defaults.get(self.new_session_model_key());
        self.view = View::new_draft(provider, configured);
        self.restore_model_preference();
    }

    pub(super) fn has_working_directory(&self) -> bool {
        if self.remote.is_some() {
            !self.folder.to_string_lossy().trim().is_empty()
        } else {
            self.folder.is_dir()
        }
    }

    pub(super) fn choose_draft_directory(&mut self) {
        if self.remote.is_some() {
            self.open_action(ActionBody::DraftDirectory(self.folder.to_string_lossy().into_owned()));
        } else {
            let mut picker = rfd::FileDialog::new()
                .set_title(self.language.text("选择 Naro 的工作目录"));
            if self.folder.is_dir() {
                picker = picker.set_directory(&self.folder);
            }
            if let Some(path) = picker.pick_folder() {
                self.set_draft_directory(path);
            }
        }
    }

    pub(super) fn set_draft_directory(&mut self, path: PathBuf) {
        if self.folder == path {
            return;
        }
        let belongs_to_project = !path.as_os_str().is_empty()
            && self.view.project_id.as_deref()
                .and_then(|id| self.project_by_id(id))
                .is_some_and(|project| path.starts_with(&project.root_path));
        if !belongs_to_project {
            self.view.project_id = None;
        }
        self.view.clear_startup_settings();
        self.folder = path;
    }

    pub(super) fn restore_model_preference(&mut self) {
        let provider = self.view.target_provider;
        let defaults = self.new_session_defaults.get(self.new_session_model_key());
        self.view.selection = defaults
            .filter(|_| self.view.is_new())
            .and_then(|defaults| defaults.models.get(&provider))
            .or_else(|| self.model_preferences.get(&provider))
            .cloned()
            .unwrap_or_default();
        self.view.needs_model_reselect = None;
        if let Some(catalog) = self.models.get(&provider) {
            self.view.select_initial_model(catalog);
        }
        if !self.view.is_new() {
            // A provider preference supplies the model for a switch. The session may
            // already have its own effort for that model.
            let inherited_effort = self.view.selection.reasoning_effort.take();
            self.view.selection.reasoning_effort = self.selected_reasoning_effort(self.models.get(&provider))
                .map(str::to_owned)
                .or(inherited_effort);
        }
    }

    pub(super) fn select_target_provider(&mut self, ctx: &egui::Context, next: Provider) {
        if self.view.target_provider == next {
            return;
        }
        self.view.target_provider = next;
        self.view.target_provider_explicit = true;
        self.view.preview_model_change = true;
        if self.view.is_new() {
            self.view.provider = next;
            if next != Provider::Claude {
                self.view.startup.worktree.clear();
            }
        }
        self.restore_model_preference();
        self.restore_permission_mode(ctx);
        self.load_models(ctx, next, false);
    }

    pub(super) fn restore_permission_mode(&mut self, ctx: &egui::Context) {
        self.permission_serial += 1;
        let serial = self.permission_serial;
        let provider = self.view.target_provider;
        let target = self.view.permission_target();
        self.view.permission_mode = None;
        if self.remote.is_some() {
            self.permission_pending = true;
            self.background(ctx, move |workspace| {
                Update::Permission(serial, workspace.permission_mode(provider, &target))
            });
        } else {
            self.finish_permission(self.service.permission_mode(provider, &target));
        }
    }

    pub(super) fn save_permission_mode(&mut self, ctx: &egui::Context, mode: Option<String>) {
        self.permission_serial += 1;
        let serial = self.permission_serial;
        let provider = self.view.target_provider;
        let target = self.view.permission_target();
        if self.remote.is_some() {
            self.permission_pending = true;
            self.background(ctx, move |workspace| {
                let result = workspace.save_permission_mode(provider, &target, mode.as_deref());
                Update::Permission(serial, result.map(|()| mode))
            });
        } else {
            let result = self
                .service
                .save_permission_mode(provider, &target, mode.as_deref());
            self.finish_permission(result.map(|()| mode));
        }
    }

    pub(super) fn finish_permission(&mut self, result: Result<Option<String>, String>) {
        self.permission_pending = false;
        match result {
            Ok(mode) => self.view.permission_mode = mode,
            Err(problem) => {
                self.note = Some(problem);
            }
        }
    }

    pub(super) fn reset_snapshot_poll(&mut self) {
        self.snapshot_serial += 1;
        self.snapshot_pending = false;
        self.last_snapshot = Instant::now() - Duration::from_secs(1);
    }

    pub(super) fn begin_navigation(&mut self) {
        self.epoch += 1;
        self.reference_picker = None;
        self.reference_opening = None;
        self.reference_takeover_pending = false;
        self.view.reference_to_open = None;
        self.view.reset_chat_scroll = true;
        self.history_serial += 1;
        self.view.history_loading = false;
        self.view.history_attention_reply = None;
        self.view.unavailable_attention_reply = None;
        self.view.detached_attention_reply = None;
        self.view.attention_error = None;
        self.view.agent_inspection = None;
        self.snapshot_error = None;
        self.reset_snapshot_poll();
    }

    pub(super) fn outgoing_conversation(&self) -> OutgoingConversation {
        let target = if let Some(conv_id) = &self.view.id {
            OutgoingTarget::Conversation(conv_id.clone())
        } else if let Some(run) = &self.view.run {
            OutgoingTarget::Run(run.clone())
        } else {
            OutgoingTarget::New(self.folder.clone(), self.view.project_id.clone())
        };
        OutgoingConversation {
            scope: self.model_catalog_scope(),
            target,
        }
    }

    pub(super) fn selected_reasoning_effort(&self, catalog: Option<&ModelCatalog>) -> Option<&str> {
        self.conversation_preferences.selected_effort(
            &self.outgoing_conversation(), &self.view, self.view.selected_model(catalog)?, catalog,
        )
    }

    pub(super) fn selected_fast_mode(&self, catalog: Option<&ModelCatalog>) -> Option<bool> {
        let model = self.view.selected_model(catalog)?;
        if catalog
            .and_then(|catalog| catalog.models.iter().find(|choice| choice.id == model))
            .is_some_and(|choice| !choice.fast_mode)
        {
            return None;
        }
        self.view.selection.fast_mode.or_else(|| {
            if self.view.is_new() {
                return None;
            }
            self.conversation_preferences.speeds.get(
                &self.outgoing_conversation(),
                self.view.target_provider,
                model,
            )
        })
    }

    pub(super) fn remember_conversation_speed(&mut self, model: String, fast: bool) {
        let key = self.outgoing_conversation();
        if !matches!(key.target, OutgoingTarget::New(..)) {
            self.conversation_preferences.speeds
                .save(key, self.view.target_provider, model, fast);
        }
    }

    pub(super) fn conversation_layout_scope(&self) -> ModelCatalogScope {
        // Use the pairing identity that survives renewal, just as the usage cache does.
        self.remote
            .as_ref()
            .map_or(ModelCatalogScope::Local, RemoteClient::usage_scope)
    }

    pub(super) fn remember_conversation_layout(&mut self) {
        let scope = self.conversation_layout_scope();
        self.conversation_preferences.remember_layout(scope, &self.view);
    }

    pub(super) fn park_conversation(&mut self) {
        self.remember_conversation_layout();
        self.files.park_for_conversation(self.view.id.as_deref());
        self.view.reference_to_open = None;
        if self.view.local_id.is_none() && self.view.id.is_some()
            && (!self.view.references.is_empty() || self.view.other_drafts.iter().any(|draft| !draft.references.is_empty()))
        {
            self.view.local_id = Some(uuid::Uuid::new_v4());
        }
        if let Some(id) = self.view.local_id
            && (self.view.pending()
                || self.view.has_draft()
                || !self.view.other_drafts.is_empty()
                || !self
                    .conversations
                    .iter()
                    .any(|row| Some(&row.id) == self.view.id.as_ref()))
        {
            let next = View::new(self.view.target_provider);
            let local = LocalConversation {
                scope: self.model_catalog_scope(),
                folder: self.folder.clone(),
                view: std::mem::replace(&mut self.view, next),
            };
            self.local_conversations.insert(id, local);
            return;
        }
        if let Some(snapshot) = self.view.snapshot.take() {
            self.recent_run_snapshots.remember(
                self.model_catalog_scope(),
                snapshot,
                self.view.transcript.messages.len(),
            );
        }
        self.park_outgoing();
    }

    pub(super) fn merge_confirmed_local_conversations(&mut self) {
        let scope = self.model_catalog_scope();
        let confirmed: HashSet<_> = self.conversations.iter().map(|row| row.id.as_str()).collect();
        self.local_conversations.retain(|_, local| {
            let view = &mut local.view;
            let Some(id) = &view.id else {
                return true;
            };
            if local.scope != scope
                || view.pending()
                || view.has_draft()
                || !view.other_drafts.is_empty()
                || !confirmed.contains(id.as_str())
            {
                return true;
            }
            if !view.outgoing.is_empty() {
                let key = OutgoingConversation {
                    scope: scope.clone(),
                    target: OutgoingTarget::Conversation(id.clone()),
                };
                self.parked_outgoing
                    .entry(key)
                    .or_default()
                    .messages
                    .append(&mut view.outgoing);
            }
            if let Some(snapshot) = view.snapshot.take() {
                self.recent_run_snapshots.remember(
                    scope.clone(),
                    snapshot,
                    view.transcript.messages.len(),
                );
            }
            false
        });
    }

    pub(super) fn park_outgoing(&mut self) {
        if self.view.outgoing.is_empty() && self.view.submission.is_none() {
            return;
        }
        self.parked_outgoing.insert(
            self.outgoing_conversation(),
            ParkedOutgoing {
                messages: std::mem::take(&mut self.view.outgoing),
                submission: self.view.submission.take(),
            },
        );
    }

    pub(super) fn restore_outgoing(&mut self, ctx: &egui::Context) {
        let mut key = self.outgoing_conversation();
        let parked = self.parked_outgoing.remove(&key).or_else(|| {
            key.target = OutgoingTarget::Run(self.view.run.as_ref()?.clone());
            self.parked_outgoing.remove(&key)
        });
        if let Some(parked) = parked {
            self.view.outgoing = parked.messages;
            self.view.submission = parked.submission;
            View::reconcile_saved_messages(&mut self.view.outgoing, &self.view.transcript);
            if self.remote.is_some() {
                self.refresh_outgoing_snapshots(ctx);
            } else {
                let runs: HashSet<_> = self
                    .view
                    .outgoing
                    .iter()
                    .filter_map(|message| message.run.clone())
                    .collect();
                for id in runs {
                    if let Ok(run) = self.service.run(&id) {
                        let snapshot = run.snapshot();
                        View::reconcile_messages(&mut self.view.outgoing, &snapshot);
                        if snapshot.status == Status::Running && self.view.run.is_none() {
                            self.view.track_run(&snapshot.run);
                        }
                    } else {
                        self.view.mark_missing_run(&id, "");
                    }
                }
            }
        }
    }

    pub(super) fn refresh_outgoing_snapshots(&self, ctx: &egui::Context) {
        let Some(remote) = &self.remote else {
            return;
        };
        let runs = self
            .view
            .outgoing
            .iter()
            .filter(|message| {
                message.accepted
                    || message.follow_up_id.is_some()
                    || message
                        .failure
                        .as_ref()
                        .is_some_and(|failure| failure.unconfirmed)
            })
            .filter_map(|message| message.run.clone())
            .filter(|id| self.view.run.as_ref() != Some(id))
            .collect::<HashSet<_>>();
        for id in runs {
            let remote = remote.clone();
            let epoch = self.epoch;
            self.background(ctx, move |_| {
                let result = remote.snapshot(&id);
                Update::OutgoingSnapshot(epoch, id, result)
            });
        }
    }

    pub(super) fn current_git_cwd(&self) -> Option<PathBuf> {
        let path = self
            .view
            .session
            .as_ref()
            .map(|session| &session.cwd)
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(|| (!self.folder.as_os_str().is_empty()).then_some(&self.folder))?;
        Some(path.clone())
    }

    pub(super) fn sync_git_cwd(&mut self, ctx: &egui::Context) {
        let cwd = self.current_git_cwd();
        self.tree.set_root(cwd.clone());
        let changed = self.git.set_cwd(cwd);
        let focused = ctx.input(|input| input.events.contains(&egui::Event::WindowFocused(true)));
        if changed || focused {
            self.refresh_git(ctx);
        }
    }

    pub(super) fn toggle_tree_panel(&mut self, ctx: &egui::Context) {
        if self.tree.is_open() {
            self.tree.close();
            return;
        }
        self.git.close();
        self.files.close();
        let cwd = self.current_git_cwd();
        self.tree.set_root(cwd.clone());
        self.tree.open();
        self.git.set_cwd(cwd);
        self.refresh_git(ctx);
    }

    pub(super) fn handle_tree_command(&mut self, ctx: &egui::Context, command: file_tree::TreeCommand) {
        match command {
            file_tree::TreeCommand::Close => self.tree.close(),
            file_tree::TreeCommand::Refresh => {
                self.tree.refresh();
                self.refresh_git(ctx);
            }
            file_tree::TreeCommand::OpenFile(path) => {
                let Some(cwd) = self.current_git_cwd() else {
                    return;
                };
                self.tree.close();
                self.files.open_from_tree(ctx, path, &cwd);
            }
        }
    }

    pub(super) fn toggle_git_panel(&mut self, ctx: &egui::Context) {
        if self.git.is_open() {
            self.git.close();
            return;
        }
        self.files.close();
        self.tree.close();
        self.git.open = true;
        let cwd = self.current_git_cwd();
        self.git.set_cwd(cwd);
        self.refresh_git(ctx);
    }

    pub(super) fn refresh_git(&mut self, ctx: &egui::Context) {
        if self.git.action_pending || self.git.loading {
            return;
        }
        let Some(cwd) = self.current_git_cwd() else {
            self.git.loading = false;
            return;
        };
        self.git.cwd = Some(cwd.clone());
        self.git.serial += 1;
        let serial = self.git.serial;
        self.git.loading = true;
        self.background(ctx, move |workspace| {
            Update::GitStatus(serial, workspace.git_status(&cwd))
        });
    }

    pub(super) fn load_git_diff(&mut self, ctx: &egui::Context, request: crate::git::GitDiffRequest) {
        let Some(cwd) = self.git.cwd.clone().or_else(|| self.current_git_cwd()) else {
            return;
        };
        self.git.diff_serial += 1;
        let serial = self.git.diff_serial;
        self.git.diff_loading = true;
        self.git.diff_error = None;
        self.background(ctx, move |workspace| {
            Update::GitDiff(serial, workspace.git_diff(&cwd, &request))
        });
    }

    pub(super) fn run_git_action(&mut self, ctx: &egui::Context, action: crate::git::GitAction) {
        if self.git.action_pending {
            return;
        }
        let Some(cwd) = self.git.cwd.clone().or_else(|| self.current_git_cwd()) else {
            return;
        };
        self.git.serial += 1;
        let serial = self.git.serial;
        self.git.action_pending = true;
        self.git.loading = false;
        self.git.error = None;
        self.git.notice = None;
        let action_for_update = action.clone();
        self.background(ctx, move |workspace| {
            let result = workspace.git_action(&cwd, &action);
            Update::GitAction(serial, action_for_update, result)
        });
    }

    pub(super) fn generate_git_commit_message(&mut self, ctx: &egui::Context, amend: bool) {
        if self.git.generating_message || self.git.action_pending {
            return;
        }
        let Some(cwd) = self.git.cwd.clone().or_else(|| self.current_git_cwd()) else {
            return;
        };
        self.git.generate_serial += 1;
        let serial = self.git.generate_serial;
        self.git.generating_message = true;
        self.git.error = None;
        self.git.notice = None;
        let provider = Some(self.view.provider);
        let model = self
            .view
            .selected_model(self.models.get(&self.view.provider))
            .map(str::to_owned);
        let language = Some(self.language.code().to_owned());
        self.background(ctx, move |workspace| {
            let result = workspace.git_generate_commit_message(
                &cwd,
                amend,
                provider,
                model.as_deref(),
                language.as_deref(),
            );
            Update::GitCommitMessage(serial, result)
        });
    }

    pub(super) fn handle_git_command(&mut self, ctx: &egui::Context, command: git::GitCommand) {
        match command {
            git::GitCommand::Refresh => {
                if self.git.action_pending {
                    return;
                }
                self.git.error = None;
                self.refresh_git(ctx);
                if let Some(selected) = &self.git.selected_diff
                    && !matches!(selected, git::SelectedDiff::Conflict(_))
                {
                    self.load_git_diff(ctx, selected.to_request(self.git.diff_modal.open && !self.git.diff_modal.hunk_mode));
                }
            }
            git::GitCommand::LoadDiff(request) => self.load_git_diff(ctx, request),
            git::GitCommand::RunAction(action) => self.run_git_action(ctx, action),
            git::GitCommand::GenerateCommitMessage { amend } => {
                self.generate_git_commit_message(ctx, amend);
            }
            git::GitCommand::Close => self.git.close(),
        }
    }

}
