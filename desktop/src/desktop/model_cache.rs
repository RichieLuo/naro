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
        for entry in cache.scopes.values_mut().flat_map(HashMap::values_mut) {
            entry.catalog = entry
                .serialized
                .as_deref()
                .and_then(|json| remote::decode_model_catalog(json).ok());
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
            Ok(catalog) => {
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
    pub(super) provider: Provider,
    pub(super) target: OutgoingTarget,
}

#[derive(Clone, Deserialize, Hash, PartialEq, Eq, Serialize)]
pub(super) enum OutgoingTarget {
    Session(String),
    Run(String),
    New(PathBuf, Option<String>),
}

impl OutgoingConversation {
    pub(super) fn for_run(scope: ModelCatalogScope, run: &RunSummary) -> Self {
        Self {
            scope,
            provider: run.provider,
            target: run.session_id.as_ref().map_or_else(
                || OutgoingTarget::Run(run.id.clone()),
                |id| OutgoingTarget::Session(id.clone()),
            ),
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

    pub(super) fn remember_submission(&mut self, key: &OutgoingConversation, message: &OutgoingMessage) {
        if let (Some(model), Some(fast)) = (&message.options.model, message.options.fast_mode) {
            self.0
                .entry(key.clone())
                .or_default()
                .entry(message.provider)
                .or_insert_with(|| ConversationSpeed {
                    model: model.clone(),
                    fast,
                });
        }
    }

    pub(super) fn associate_session(&mut self, scope: &ModelCatalogScope, run: &RunSummary) {
        let Some(session) = &run.session_id else {
            return;
        };
        let mut key = OutgoingConversation {
            scope: scope.clone(),
            provider: run.provider,
            target: OutgoingTarget::Run(run.id.clone()),
        };
        if let Some(speeds) = self.0.remove(&key) {
            key.target = OutgoingTarget::Session(session.clone());
            let saved = self.0.entry(key).or_default();
            for (provider, speed) in speeds {
                saved.entry(provider).or_insert(speed);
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
                    || (previous.provider == snapshot.run.provider
                        && previous.session_id.is_some()
                        && previous.session_id == snapshot.run.session_id))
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
                && run.provider == view.provider
                && view.run.as_ref().map_or_else(
                    || view.id.is_some() && view.id == run.session_id,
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

