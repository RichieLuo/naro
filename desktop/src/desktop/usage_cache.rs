use super::*;
use std::time::SystemTime;

const STORAGE_KEY: &str = "usage_reports_v1";

#[derive(Default, Deserialize, Serialize)]
pub(super) struct UsageCache {
    local: WorkspaceUsage,
    remote: HashMap<ModelCatalogScope, WorkspaceUsage>,
    #[serde(skip)]
    active: Option<ModelCatalogScope>,
    #[serde(skip)]
    pub(super) dirty: bool,
}

impl UsageCache {
    pub(super) fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        storage
            .and_then(|storage| eframe::get_value(storage, STORAGE_KEY))
            .unwrap_or_default()
    }

    pub(super) fn activate(&mut self, scope: Option<ModelCatalogScope>) {
        let previous = self.current_mut();
        previous.tokens.request = None;
        for quota in previous.quotas.values_mut() {
            quota.request = None;
        }
        if let Some(scope @ ModelCatalogScope::Remote { device, .. }) = &scope {
            let count = self.remote.len();
            self.remote.retain(|key, _| {
                key == scope
                    || !matches!(key, ModelCatalogScope::Remote { device: old, .. } if old == device)
            });
            self.dirty |= self.remote.len() != count;
        }
        if let Some(scope) = &scope {
            self.remote.entry(scope.clone()).or_default();
        }
        self.active = scope;
    }

    pub(super) fn current(&self) -> &WorkspaceUsage {
        match &self.active {
            Some(scope) => &self.remote[scope],
            None => &self.local,
        }
    }

    pub(super) fn current_mut(&mut self) -> &mut WorkspaceUsage {
        match &self.active {
            Some(scope) => self.remote.entry(scope.clone()).or_default(),
            None => &mut self.local,
        }
    }

    pub(super) fn complete<T>(
        &mut self,
        select: impl Fn(&mut WorkspaceUsage) -> &mut UsageData<T>,
        id: uuid::Uuid,
        result: Result<T, String>,
    ) {
        if !select(self.current_mut()).matches_request(id) {
            return;
        }
        if self.active.is_some()
            && let Err(error) = &result
            && collaboration::is_access_denied(error)
        {
            let usage = self.current_mut();
            *usage = WorkspaceUsage::default();
            select(usage).error = Some(error.clone());
            self.dirty = true;
        } else {
            let changed = select(self.current_mut()).finish(result);
            self.dirty |= changed;
        }
    }

    pub(super) fn forget_remote(&mut self) {
        self.dirty |= !self.remote.is_empty();
        self.remote.clear();
        if let Some(scope) = &self.active {
            self.remote.insert(scope.clone(), WorkspaceUsage::default());
        }
    }

    pub(super) fn persist(&mut self, storage: &mut dyn eframe::Storage) {
        if self.dirty {
            eframe::set_value(storage, STORAGE_KEY, self);
            self.dirty = false;
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct WorkspaceUsage {
    pub(super) tokens: UsageData<UsageReport>,
    pub(super) quotas: HashMap<Provider, UsageData<Quota>>,
}

impl WorkspaceUsage {
    pub(super) fn quota_mut(&mut self, provider: Provider) -> &mut UsageData<Quota> {
        self.quotas.entry(provider).or_default()
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct UsageData<T> {
    pub(super) value: Option<T>,
    pub(super) updated: Option<i64>,
    #[serde(skip)]
    pub(super) error: Option<String>,
    #[serde(skip)]
    request: Option<UsageRequest>,
}

struct UsageRequest {
    id: uuid::Uuid,
    manual: bool,
}

impl<T> Default for UsageData<T> {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<T> UsageData<T> {
    const EMPTY: Self = Self {
        value: None,
        updated: None,
        error: None,
        request: None,
    };

    pub(super) fn pending(&self) -> bool {
        self.request.is_some()
    }

    pub(super) fn spinning(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.manual || self.value.is_none())
    }

    pub(super) fn start(&mut self, force: bool) -> Option<uuid::Uuid> {
        if let Some(request) = &mut self.request {
            request.manual |= force;
            return None;
        }
        let id = uuid::Uuid::new_v4();
        self.request = Some(UsageRequest { id, manual: force });
        if self.value.is_none() {
            self.error = None;
        }
        Some(id)
    }

    fn matches_request(&self, id: uuid::Uuid) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.id == id)
    }

    pub(super) fn finish(&mut self, result: Result<T, String>) -> bool {
        self.request = None;
        match result {
            Ok(value) => {
                self.value = Some(value);
                self.error = None;
                self.updated = Some(engine::unix_time(SystemTime::now()));
                true
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }
}
