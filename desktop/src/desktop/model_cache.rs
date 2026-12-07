use super::*;

pub(super) const MODEL_CATALOG_STORAGE_KEY: &str = "model_catalogs_v1";

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub(super) enum ModelCatalogScope {
    Local,
    Remote { device: String, pairing: String },
}

impl ModelCatalogScope {
    pub(super) fn remote(address: &str, credential: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        let device = format!("{:x}", Sha256::digest(address.as_bytes()));
        let mut pairing = Sha256::new();
        pairing.update(address.as_bytes());
        pairing.update([0]);
        pairing.update(credential);
        Self::Remote {
            device,
            pairing: format!("{:x}", pairing.finalize()),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct ModelCatalogCache {
    pub(super) scopes: HashMap<ModelCatalogScope, HashMap<Provider, CachedModelCatalog>>,
    #[serde(skip)]
    pub(super) dirty: bool,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct CachedModelCatalog {
    // Reuse the remote wire decoder: ModelCatalog has a static permission string and
    // intentionally does not implement Deserialize. The JSON also provides equality.
    pub(super) serialized: Option<String>,
    #[serde(skip)]
    pub(super) catalog: Option<ModelCatalog>,
    #[serde(skip)]
    pub(super) validation_started: bool,
    #[serde(skip)]
    pub(super) request: Option<ModelCatalogRequest>,
    #[serde(skip)]
    pub(super) error: Option<String>,
}

pub(super) struct ModelCatalogRequest {
    pub(super) id: uuid::Uuid,
    pub(super) manual: bool,
}

impl ModelCatalogCache {
    pub(super) fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        let mut cache: Self = storage
            .and_then(|storage| eframe::get_value(storage, MODEL_CATALOG_STORAGE_KEY))
            .unwrap_or_default();
        for (&provider, entry) in cache.scopes.values_mut().flat_map(HashMap::iter_mut) {
            entry.catalog = entry
                .serialized
                .as_deref()
                .and_then(|json| remote::decode_model_catalog(json).ok());
            if let Some(catalog) = &mut entry.catalog {
                match provider {
                    Provider::Codex => {
                        for model in &mut catalog.models {
                            model.default_fast_mode = model.fast_mode.then_some(false);
                        }
                    }
                    Provider::Grok => catalog.sort_grok_efforts(),
                    _ => {}
                }
            }
            // Canonicalize once, rather than decoding persisted JSON on every opening.
            entry.serialized = entry
                .catalog
                .as_ref()
                .and_then(|catalog| serde_json::to_string(catalog).ok());
        }
        cache
    }

    pub(super) fn activate(&mut self, scope: &ModelCatalogScope) {
        if let ModelCatalogScope::Remote { device, .. } = scope {
            let count = self.scopes.len();
            // A fresh pairing for the same device must neither reuse its old catalog
            // nor accept a response still in flight under the previous credentials.
            self.scopes.retain(|key, _| {
                key == scope
                    || !matches!(key, ModelCatalogScope::Remote { device: old, .. } if old == device)
            });
            self.dirty |= self.scopes.len() != count;
        }
        self.scopes.entry(scope.clone()).or_default();
    }

    pub(super) fn catalogs(&self, scope: &ModelCatalogScope) -> HashMap<Provider, ModelCatalog> {
        self.scopes
            .get(scope)
            .into_iter()
            .flat_map(|entries| entries.iter())
            .filter_map(|(&provider, entry)| Some((provider, entry.catalog.clone()?)))
            .collect()
    }

    pub(super) fn entry(&self, scope: &ModelCatalogScope, provider: Provider) -> Option<&CachedModelCatalog> {
        self.scopes.get(scope)?.get(&provider)
    }

    pub(super) fn start(
        &mut self,
        scope: &ModelCatalogScope,
        provider: Provider,
        manual: bool,
    ) -> Option<uuid::Uuid> {
        let entry = self
            .scopes
            .entry(scope.clone())
            .or_default()
            .entry(provider)
            .or_default();
        if let Some(request) = &mut entry.request {
            // A manual click can join an in-flight launch check without a second read.
            request.manual |= manual;
            return None;
        }
        if !manual && entry.validation_started {
            return None;
        }
        entry.validation_started = true;
        entry.error = None;
        let id = uuid::Uuid::new_v4();
        entry.request = Some(ModelCatalogRequest { id, manual });
        Some(id)
    }

    // None means obsolete; Some(false) is a successful no-op or a retained stale list.
    pub(super) fn complete(
        &mut self,
        scope: &ModelCatalogScope,
        provider: Provider,
        id: uuid::Uuid,
        result: Result<ModelCatalog, String>,
    ) -> Option<bool> {
        let entry = self.scopes.get_mut(scope)?.get_mut(&provider)?;
        if entry
            .request
            .as_ref()
            .is_none_or(|request| request.id != id)
        {
            return None;
        }
        let request = entry.request.take()?;
        match result {
            Ok(mut catalog) => {
                if provider == Provider::Grok {
                    catalog.sort_grok_efforts();
                }
                entry.error = None;
                let serialized = serde_json::to_string(&catalog).ok()?;
                if entry.serialized.as_ref() == Some(&serialized) {
                    return Some(false);
                }
                entry.serialized = Some(serialized);
                entry.catalog = Some(catalog);
                self.dirty = true;
                Some(true)
            }
            Err(error) => {
                // Warm automatic failures are silent. On a cold failure the existing
                // small popup error explains why there are no choices; refresh can retry.
                if request.manual || entry.catalog.is_none() {
                    entry.error = Some(error);
                }
                Some(false)
            }
        }
    }

    pub(super) fn invalidate(&mut self, scope: &ModelCatalogScope) {
        self.scopes.remove(scope);
        self.dirty = true;
    }

    pub(super) fn persist(&mut self, storage: &mut dyn eframe::Storage) {
        if self.dirty {
            eframe::set_value(storage, MODEL_CATALOG_STORAGE_KEY, self);
            self.dirty = false;
        }
    }
}

#[derive(Clone, Deserialize, Hash, PartialEq, Eq, Serialize)]
pub(super) struct OutgoingConversation {
    pub(super) scope: ModelCatalogScope,
    pub(super) target: OutgoingTarget,
}

#[derive(Clone, Deserialize, Hash, PartialEq, Eq, Serialize)]
pub(super) enum OutgoingTarget {
    Conversation(String),
    Run(String),
    New(PathBuf, Option<String>),
}

impl OutgoingConversation {
    pub(super) fn for_run(scope: ModelCatalogScope, run: &RunSummary) -> Self {
        Self {
            scope,
            target: if !run.conversation_id.is_empty() {
                OutgoingTarget::Conversation(run.conversation_id.clone())
            } else {
                OutgoingTarget::Run(run.id.clone())
            },
        }
    }
}

pub(super) const CONVERSATION_SPEEDS_STORAGE_KEY: &str = "conversation_speeds";

#[derive(Deserialize, Serialize)]
pub(super) struct ConversationSpeed {
    pub(super) model: String,
    pub(super) fast: bool,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct ConversationSpeeds(pub(super) HashMap<OutgoingConversation, HashMap<Provider, ConversationSpeed>>);

impl ConversationSpeeds {
    pub(super) fn get(&self, key: &OutgoingConversation, provider: Provider, model: &str) -> Option<bool> {
        let speed = self.0.get(key)?.get(&provider)?;
        (speed.model == model).then_some(speed.fast)
    }

    pub(super) fn save(&mut self, key: OutgoingConversation, provider: Provider, model: String, fast: bool) {
        self.0
            .entry(key)
            .or_default()
            .insert(provider, ConversationSpeed { model, fast });
    }
}

pub(super) const CONVERSATION_EFFORTS_STORAGE_KEY: &str = "conversation_efforts";
const CONVERSATION_LAYOUTS_STORAGE_KEY: &str = "conversation_layouts_v1";

#[derive(Default)]
pub(super) struct ConversationPreferences {
    pub(super) speeds: ConversationSpeeds,
    pub(super) efforts: HashMap<OutgoingConversation, HashMap<(Provider, String), String>>,
    layouts: HashMap<ModelCatalogScope, HashMap<String, ConversationTabs>>,
}

impl ConversationPreferences {
    pub(super) fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            speeds: storage
                .and_then(|storage| eframe::get_value(storage, CONVERSATION_SPEEDS_STORAGE_KEY))
                .unwrap_or_default(),
            efforts: storage
                .and_then(|storage| eframe::get_value(storage, CONVERSATION_EFFORTS_STORAGE_KEY))
                .unwrap_or_default(),
            layouts: storage
                .and_then(|storage| eframe::get_value(storage, CONVERSATION_LAYOUTS_STORAGE_KEY))
                .unwrap_or_default(),
        }
    }

    pub(super) fn persist(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, CONVERSATION_SPEEDS_STORAGE_KEY, &self.speeds);
        eframe::set_value(storage, CONVERSATION_EFFORTS_STORAGE_KEY, &self.efforts);
        eframe::set_value(storage, CONVERSATION_LAYOUTS_STORAGE_KEY, &self.layouts);
    }

    pub(super) fn remember_layout(&mut self, scope: ModelCatalogScope, view: &View) {
        let Some(id) = &view.id else { return };
        if view.conversation_tabs.is_default_layout() {
            self.forget_layout(&scope, id);
        } else {
            self.layouts
                .entry(scope)
                .or_default()
                .insert(id.clone(), view.conversation_tabs.clone());
        }
    }

    pub(super) fn restore_layout(&self, scope: &ModelCatalogScope, view: &mut View) {
        if let Some(tabs) = view
            .id
            .as_ref()
            .and_then(|id| self.layouts.get(scope)?.get(id))
        {
            view.conversation_tabs.clone_from(tabs);
        }
    }

    pub(super) fn forget_layout(&mut self, scope: &ModelCatalogScope, id: &str) {
        if let Some(layouts) = self.layouts.get_mut(scope) {
            layouts.remove(id);
            if layouts.is_empty() {
                self.layouts.remove(scope);
            }
        }
    }

    pub(super) fn selected_effort<'a>(
        &'a self,
        key: &OutgoingConversation,
        view: &'a View,
        model: &str,
        catalog: Option<&ModelCatalog>,
    ) -> Option<&'a str> {
        let provider = view.target_provider;
        let session_provider = view
            .session
            .as_ref()
            .map(|session| session.last_provider)
            .unwrap_or(view.provider);
        let effort = view
            .selection
            .reasoning_effort
            .as_deref()
            .or_else(|| {
                self.efforts
                    .get(key)?
                    .get(&(provider, model.into()))
                    .map(String::as_str)
            })
            .or_else(|| {
                if provider == Provider::Codex
                    && provider == session_provider
                    && view.transcript.model.as_deref() == Some(model)
                {
                    view.transcript.reasoning_effort.as_deref()
                } else {
                    None
                }
            })?;
        if let Some(catalog) = catalog {
            catalog
                .models
                .iter()
                .find(|entry| entry.id == model)?
                .reasoning_choice(Some(effort))?;
        }
        Some(effort)
    }

    pub(super) fn save_effort(
        &mut self,
        key: OutgoingConversation,
        provider: Provider,
        model: String,
        effort: String,
    ) {
        self.efforts
            .entry(key)
            .or_default()
            .insert((provider, model), effort);
    }

    pub(super) fn remember_submission(
        &mut self,
        key: &OutgoingConversation,
        provider: Provider,
        options: &ModelOptions,
    ) {
        let Some(model) = &options.model else { return };
        if let Some(fast) = options.fast_mode {
            self.speeds
                .0
                .entry(key.clone())
                .or_default()
                .entry(provider)
                .or_insert_with(|| ConversationSpeed {
                    model: model.clone(),
                    fast,
                });
        }
        if let Some(effort) = &options.reasoning_effort {
            self.efforts
                .entry(key.clone())
                .or_default()
                .entry((provider, model.clone()))
                .or_insert_with(|| effort.clone());
        }
    }

    pub(super) fn associate_session(&mut self, scope: &ModelCatalogScope, run: &RunSummary) {
        if run.conversation_id.is_empty() {
            return;
        }
        let run_key = OutgoingConversation {
            scope: scope.clone(),
            target: OutgoingTarget::Run(run.id.clone()),
        };
        let session_key = OutgoingConversation {
            scope: scope.clone(),
            target: OutgoingTarget::Conversation(run.conversation_id.clone()),
        };
        if let Some(speeds) = self.speeds.0.remove(&run_key) {
            let saved = self.speeds.0.entry(session_key.clone()).or_default();
            for (provider, speed) in speeds {
                saved.entry(provider).or_insert(speed);
            }
        }
        if let Some(efforts) = self.efforts.remove(&run_key) {
            let saved = self.efforts.entry(session_key).or_default();
            for (model, effort) in efforts {
                saved.entry(model).or_insert(effort);
            }
        }
    }
}

pub(super) struct RecentRunSnapshot {
    pub(super) scope: ModelCatalogScope,
    pub(super) snapshot: Snapshot,
    pub(super) history_count: usize,
}

#[derive(Default)]
pub(super) struct RecentRunSnapshots(pub(super) VecDeque<RecentRunSnapshot>);

impl RecentRunSnapshots {
    pub(super) fn remember(&mut self, scope: ModelCatalogScope, snapshot: Snapshot, history_count: usize) {
        self.0.retain(|entry| {
            let previous = &entry.snapshot.run;
            entry.scope != scope
                || !(previous.id == snapshot.run.id
                    || (!previous.conversation_id.is_empty()
                        && previous.conversation_id == snapshot.run.conversation_id))
        });
        self.0.push_back(RecentRunSnapshot {
            scope,
            snapshot,
            history_count,
        });
        if self.0.len() > 12 {
            self.0.pop_front();
        }
    }

    pub(super) fn take(&mut self, scope: &ModelCatalogScope, view: &View) -> Option<RecentRunSnapshot> {
        let index = self.0.iter().rposition(|entry| {
            let run = &entry.snapshot.run;
            &entry.scope == scope
                && view.run.as_ref().map_or_else(
                    || view.id.as_deref() == Some(run.conversation_id.as_str()),
                    |id| id == &run.id,
                )
        })?;
        self.0.remove(index)
    }
}

#[derive(Default)]
pub(super) struct ParkedOutgoing {
    pub(super) messages: Vec<OutgoingMessage>,
    pub(super) submission: Option<uuid::Uuid>,
}

pub(super) struct LocalConversation {
    pub(super) scope: ModelCatalogScope,
    pub(super) folder: PathBuf,
    pub(super) view: View,
}

