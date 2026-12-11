use super::*;
use crate::web::reference_links::ReferenceLinkRequest;

#[derive(Clone)]
pub(super) struct ReferenceDevice {
    pub(super) id: String,
    pub(super) name: String,
    access: ReferenceAccess,
}

#[derive(Clone)]
enum ReferenceAccess {
    Connected(Workspace),
    Paired {
        address: String,
        session_token: String,
        client_id: String,
    },
}

pub(super) struct ReferenceTarget {
    workspace: Option<Workspace>,
    conversation: NaroConversation,
    account_session: Option<String>,
}

impl ReferenceDevice {
    fn workspace(self) -> Result<Workspace, String> {
        match self.access {
            ReferenceAccess::Connected(workspace) => Ok(workspace),
            ReferenceAccess::Paired {
                address,
                session_token,
                client_id,
            } => RemoteClient::reconnect_authorized(&address, &session_token, &client_id)
                .map(Workspace::Remote),
        }
    }
}

impl Desktop {
    fn reference_devices(&self) -> Vec<ReferenceDevice> {
        let local_id = self.gateway.device_id();
        let local = ReferenceDevice {
            id: local_id.clone(),
            name: self.gateway.device_name().to_owned(),
            access: ReferenceAccess::Connected(Workspace::Local(self.service.clone())),
        };
        let current = self.remote.as_ref().and_then(|remote| {
            let url = crate::web::device_url(remote.address()).ok()?;
            Some(ReferenceDevice {
                id: url.path_segments()?.nth(1)?.to_owned(),
                name: remote.name().to_owned(),
                access: ReferenceAccess::Connected(Workspace::Remote(remote.clone())),
            })
        });
        let mut devices = vec![current.clone().unwrap_or_else(|| local.clone())];
        let Some(account) = self.gateway.remote_account() else {
            return devices;
        };
        if current.is_some() {
            devices.push(local);
        }
        let mut paired = account::saved_client_ids();
        if let Some(info) = &self.account_info
            && info.user_id == account.user_id
        {
            paired.retain(|address, _| {
                info.devices
                    .iter()
                    .any(|device| device.device_url == *address)
            });
        }
        paired.extend(
            self.shared_computers
                .iter()
                .map(|(url, device)| (url.clone(), device.client_id.clone())),
        );
        let mut others = Vec::new();
        for (address, client_id) in paired {
            let Ok(url) = crate::web::device_url(&address) else {
                continue;
            };
            if url.origin().ascii_serialization() != account.relay_url {
                continue;
            }
            let Some(id) = url.path_segments().and_then(|mut parts| parts.nth(1)) else {
                continue;
            };
            if devices.iter().any(|device| device.id == id) {
                continue;
            }
            let name = self
                .shared_computers
                .get(&address)
                .map(|device| device.name.clone())
                .or_else(|| {
                    self.account_info
                        .as_ref()?
                        .devices
                        .iter()
                        .find(|device| device.id == id)
                        .map(|device| device.name.clone())
                })
                .or_else(|| {
                    self.inactive_devices
                        .get(&address)
                        .map(|(remote, _)| remote.name().to_owned())
                })
                .unwrap_or_else(|| self.language.format("设备 {id}", &[("id", &id[..6])]));
            others.push(ReferenceDevice {
                id: id.to_owned(),
                name,
                access: ReferenceAccess::Paired {
                    address,
                    session_token: account.session_token.clone(),
                    client_id,
                },
            });
        }
        others.sort_by(|left, right| {
            left.name
                .cmp(&right.name)
                .then_with(|| left.id.cmp(&right.id))
        });
        devices.extend(others);
        devices
    }

    pub(super) fn open_reference_picker(&mut self, ctx: &egui::Context) {
        let mut picker = ReferencePicker::new(uuid::Uuid::new_v4());
        picker.devices = self.reference_devices();
        self.reference_picker = Some(picker);
        self.load_reference_candidates(ctx, 0);
    }

    pub(super) fn load_reference_candidates(&mut self, ctx: &egui::Context, source: usize) {
        let Some(picker) = &mut self.reference_picker else {
            return;
        };
        picker.source = source;
        picker.result = None;
        picker.link_error = None;
        picker.project_expansion.clear();
        picker.search_project_expansion.clear();
        picker.request = uuid::Uuid::new_v4();
        let request = picker.request;
        let device = picker.devices[source].clone();
        self.background(ctx, move |_| {
            Update::ReferenceCandidates(
                request,
                device
                    .workspace()
                    .and_then(|workspace| workspace.reference_candidates()),
            )
        });
    }

    pub(super) fn pick_remote_reference(
        &mut self,
        ctx: &egui::Context,
        reference: ConversationReference,
    ) {
        let Some(picker) = &mut self.reference_picker else {
            return;
        };
        picker.linking = true;
        picker.link_error = None;
        let request = picker.request;
        let source = picker.devices[picker.source].clone();
        self.background(ctx, move |workspace| {
            let result = (|| {
                let destination = workspace.reference_context()?;
                if destination.relay_origin.is_none() {
                    return Err("请先为当前电脑启用 Naro 远程连接。".into());
                }
                let device_id = source.id.clone();
                let grant = source
                    .workspace()?
                    .issue_reference_grant(&reference.id, &destination.device_id)?;
                workspace.link_remote_reference(ReferenceLinkRequest { device_id, grant })
            })();
            Update::ReferenceLinked(request, result)
        });
    }

    pub(super) fn open_reference(&mut self, ctx: &egui::Context, reference: ConversationReference) {
        if self.reference_opening.as_ref() == Some(&reference.id) {
            return;
        }
        let remote_route = reference
            .device_id
            .as_ref()
            .zip(reference.conversation_id.as_ref());
        let source = if let Some((device_id, _)) = remote_route {
            let mut devices = self.reference_devices().into_iter();
            let is_current = devices.next().is_some_and(|device| device.id == *device_id);
            if is_current {
                None
            } else if !self.can_switch_workspace() {
                self.note = Some("当前操作完成后即可切换设备。".into());
                return;
            } else if let Some(device) = devices.find(|device| device.id == *device_id) {
                Some(device)
            } else {
                self.note = Some("请先连接来源设备。".into());
                return;
            }
        } else {
            None
        };
        self.reference_opening = Some(reference.id.clone());
        let epoch = self.epoch;
        let account_session = source
            .as_ref()
            .and_then(|_| self.gateway.remote_account())
            .map(|account| account.session_token);
        self.background(ctx, move |current| {
            let target_id = reference
                .conversation_id
                .as_deref()
                .unwrap_or(&reference.id);
            let result = (|| {
                let source = source.map(ReferenceDevice::workspace).transpose()?;
                let target = source
                    .as_ref()
                    .unwrap_or(&current)
                    .reference_target(target_id)?;
                Ok(target.map(|conversation| ReferenceTarget {
                    workspace: source,
                    conversation,
                    account_session,
                }))
            })();
            Update::ReferenceTarget(epoch, reference.id, result)
        });
    }

    pub(super) fn finish_reference_open(
        &mut self,
        ctx: &egui::Context,
        id: String,
        result: Result<Option<ReferenceTarget>, String>,
    ) {
        self.reference_opening = None;
        match result {
            Ok(Some(ReferenceTarget {
                workspace,
                conversation,
                account_session,
            })) => {
                if let Some(workspace) = workspace {
                    if self
                        .gateway
                        .remote_account()
                        .is_none_or(|account| Some(account.session_token) != account_session)
                    {
                        return;
                    }
                    if !self.can_switch_workspace() {
                        self.note = Some("当前操作完成后即可切换设备。".into());
                        return;
                    }
                    match workspace {
                        Workspace::Remote(remote) => self.finish_device_connection(ctx, remote),
                        Workspace::Local(_) => self.return_to_local(ctx),
                    }
                }
                if self.view.id.as_deref() != Some(conversation.id.as_str()) {
                    if self.view.id.is_some()
                        && self.view.has_draft()
                        && self.view.local_id.is_none()
                    {
                        self.view.local_id = Some(uuid::Uuid::new_v4());
                    }
                    self.open(ctx, conversation);
                }
            }
            Ok(None) => {
                self.view.unavailable_references.insert(id);
                self.note = Some(crate::service::references::MISSING_REFERENCE.into());
            }
            Err(error) => self.note = Some(error),
        }
    }

    pub(super) fn takeover_remote_conversation(
        &mut self,
        ctx: &egui::Context,
        conversation_id: String,
        project_name: Option<String>,
    ) {
        if self.reference_takeover_pending {
            return;
        }
        let Some(remote) = self.remote.clone() else {
            return;
        };
        if !self.can_switch_workspace() {
            self.note = Some("当前操作完成后即可切换设备。".into());
            return;
        }
        let Some(source_device_id) = crate::web::device_url(remote.address())
            .ok()
            .and_then(|url| url.path_segments()?.nth(1).map(str::to_owned))
        else {
            self.note = Some("无法识别来源设备。".into());
            return;
        };
        self.reference_takeover_pending = true;
        self.note = Some("正在缓存远程会话并在本机准备接管…".into());
        let epoch = self.epoch;
        let local_service = self.service.clone();
        let remote_workspace = Workspace::Remote(remote);
        self.background(ctx, move |_| {
            let result = (|| {
                let destination = local_service.reference_context()?;
                if destination.relay_origin.is_none() {
                    return Err("请先为当前电脑启用 Naro 远程连接。".into());
                }
                let grant = remote_workspace
                    .issue_reference_grant(&conversation_id, &destination.device_id)?;
                let reference = local_service.link_remote_reference(
                    ReferenceLinkRequest {
                        device_id: source_device_id,
                        grant,
                    },
                    None,
                )?;
                let local_projects = local_service
                    .workspace_snapshot(false)
                    .map(|snapshot| snapshot.projects)
                    .unwrap_or_default();
                Ok((reference, local_projects))
            })();
            Update::ReferenceTakeover(epoch, project_name, result)
        });
    }

    pub(super) fn finish_reference_takeover(
        &mut self,
        ctx: &egui::Context,
        project_name: Option<String>,
        result: Result<(ConversationReference, Vec<NaroProject>), String>,
    ) {
        self.reference_takeover_pending = false;
        match result {
            Ok((reference, local_projects)) => {
                if self.remote.is_some() {
                    if !self.can_switch_workspace() {
                        self.note = Some("当前操作完成后即可切换设备。".into());
                        return;
                    }
                    self.return_to_local(ctx);
                }
                let matched = match_local_project(&local_projects, project_name.as_deref())
                    .or_else(|| {
                        self.view
                            .project_id
                            .as_deref()
                            .and_then(|id| local_projects.iter().find(|p| p.id == id))
                    })
                    .or_else(|| local_projects.iter().find(|p| !p.archived));
                let (folder, project_id) = matched
                    .map(|project| (Some(project.root_path.clone()), Some(project.id.clone())))
                    .unwrap_or((None, None));
                self.new_view(ctx, folder, project_id);
                self.view.references.push(reference);
                self.view.draft = self
                    .language
                    .text("请先阅读引用的会话，了解已完成的工作和未完成事项，结合本机代码继续推进后续任务。")
                    .to_owned();
                self.restore_composer_focus = true;
                self.note = Some(
                    self.language
                        .text("已缓存远程会话并在本机创建接管草稿，对方关机后也可继续。")
                        .to_owned(),
                );
            }
            Err(error) => self.note = Some(error),
        }
    }
}

pub(super) fn match_local_project<'a>(
    projects: &'a [NaroProject],
    project_name: Option<&str>,
) -> Option<&'a NaroProject> {
    let target = project_name?.trim();
    if target.is_empty() {
        return None;
    }
    let target_lower = target.to_lowercase();
    projects
        .iter()
        .find(|project| !project.archived && project.name.trim().to_lowercase() == target_lower)
        .or_else(|| {
            projects.iter().find(|project| {
                !project.archived
                    && project
                        .root_path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.to_lowercase() == target_lower)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::match_local_project;
    use crate::service::NaroProject;
    use std::path::PathBuf;

    fn project(id: &str, name: &str, root: &str, archived: bool) -> NaroProject {
        NaroProject {
            id: id.into(),
            name: name.into(),
            root_path: PathBuf::from(root),
            managed_workspace: false,
            extra_roots: Vec::new(),
            pinned: false,
            archived,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn match_local_project_prefers_active_name_then_folder_basename() {
        let projects = vec![
            project("p1", "naro-link", "/tmp/archived-naro", true),
            project("p2", "Naro", "/Volumes/0/WorkSpace/naro-link", false),
            project("p3", "Other", "/Volumes/0/WorkSpace/other", false),
        ];
        assert_eq!(
            match_local_project(&projects, Some("naro")).map(|p| p.id.as_str()),
            Some("p2")
        );
        assert_eq!(
            match_local_project(&projects, Some("naro-link")).map(|p| p.id.as_str()),
            Some("p2")
        );
        assert_eq!(match_local_project(&projects, Some("missing")), None);
    }
}
