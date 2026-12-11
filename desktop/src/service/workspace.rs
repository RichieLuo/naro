use super::*;
use std::process::Command;

#[derive(Clone, Debug, Default)]
pub(super) struct Workspace {
    paths: Vec<PathBuf>,
    git_common: Vec<PathBuf>,
}

fn path_key(path: PathBuf) -> PathBuf {
    // macOS defaults to case-insensitive APFS; conservatively collide case
    // variants (also safe on case-sensitive APFS). Windows likewise.
    if cfg!(any(target_os = "macos", windows)) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path
    }
}

impl Workspace {
    pub(super) fn fallback(cwd: PathBuf) -> Self {
        Self {
            paths: vec![path_key(cwd)],
            git_common: Vec::new(),
        }
    }

    pub(super) fn resolve(cwd: &Path, additional: &[PathBuf]) -> Result<Self, String> {
        let mut workspace = Self::default();
        for path in std::iter::once(cwd).chain(additional.iter().map(PathBuf::as_path)) {
            let path = path
                .canonicalize()
                .map_err(|_| "Cannot resolve workspace directory")?;
            if !path.is_dir() {
                return Err("Workspace must be a directory".into());
            }
            workspace.paths.push(path_key(path.clone()));
            // Do not consult shell init, fsmonitor or inherited Git directory
            // overrides. rev-parse runs no repo hooks and cannot write the tree.
            let mut command = Command::new("git");
            command
                .args([
                    "-c",
                    "core.fsmonitor=false",
                    "rev-parse",
                    "--show-toplevel",
                    "--path-format=absolute",
                    "--git-common-dir",
                ])
                .current_dir(&path)
                .env("GIT_OPTIONAL_LOCKS", "0");
            for (key, _) in
                std::env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_"))
            {
                command.env_remove(key);
            }
            command.env("GIT_OPTIONAL_LOCKS", "0");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            let output = command
                .output()
                .map_err(|_| "Cannot inspect Git workspace ownership")?;
            if output.status.success() {
                let text = std::str::from_utf8(&output.stdout)
                    .map_err(|_| "Git workspace path is not UTF-8")?;
                let mut lines = text.lines();
                let root = lines
                    .next()
                    .ok_or("Git did not return its workspace root")?;
                let common = lines
                    .next()
                    .ok_or("Git did not return its shared directory")?;
                workspace.paths.push(path_key(
                    Path::new(root)
                        .canonicalize()
                        .map_err(|_| "Cannot resolve Git workspace root")?,
                ));
                workspace.git_common.push(path_key(
                    Path::new(common)
                        .canonicalize()
                        .map_err(|_| "Cannot resolve Git common directory")?,
                ));
            } else {
                let error = String::from_utf8_lossy(&output.stderr);
                if !error.contains("not a git repository")
                    && !error.contains("Not a git repository")
                {
                    return Err(
                        "Cannot establish Git workspace ownership; lease admission denied".into(),
                    );
                }
            }
        }
        workspace.paths.sort();
        workspace.paths.dedup();
        workspace.git_common.sort();
        workspace.git_common.dedup();
        Ok(workspace)
    }

    pub(super) fn conflicts(&self, other: &Self) -> bool {
        self.paths.iter().any(|left| {
            other
                .paths
                .iter()
                .any(|right| left.starts_with(right) || right.starts_with(left))
        }) || self
            .git_common
            .iter()
            .any(|left| other.git_common.contains(left))
    }
}

#[derive(Default)]
pub(super) struct Leases(HashMap<String, Workspace>);

impl Leases {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn admit(&self, workspace: &Workspace, owner: Option<&str>) -> Result<(), String> {
        if let Some(owner) = owner {
            let held = self
                .0
                .get(owner)
                .ok_or("Helper workspace lease is missing")?;
            if !workspace
                .paths
                .iter()
                .all(|path| held.paths.iter().any(|root| path.starts_with(root)))
            {
                return Err("Helper run is outside its leased workspace".into());
            }
        }
        if self
            .0
            .iter()
            .any(|(id, held)| Some(id.as_str()) != owner && workspace.conflicts(held))
        {
            return Err(
                "Workspace is leased by a Naro helper through its write/evidence window".into(),
            );
        }
        Ok(())
    }
}

impl Service {
    pub fn acquire_helper_workspace(&self, cwd: &Path, id: &str) -> Result<(), String> {
        if !engine::likely_id(id) {
            return Err("Invalid helper lease ID".into());
        }
        let workspace = Workspace::resolve(cwd, &[])?;
        let mut leases = self.0.workspaces.lock().unwrap();
        if self.0.restarting_for_update.load(Ordering::Relaxed) {
            return Err("Naro is restarting".into());
        }
        if let Some(held) = leases.0.get(id) {
            return if held.paths == workspace.paths && held.git_common == workspace.git_common {
                Ok(())
            } else {
                Err("Helper lease ID already owns a different workspace".into())
            };
        }
        leases.admit(&workspace, None)?;
        let runs = self.0.runs.lock().unwrap();
        if runs.values().any(|run| {
            run.view.lock().unwrap().finished.is_none() && run.workspace.conflicts(&workspace)
        }) {
            return Err("Workspace has an active ordinary run or queued follow-up".into());
        }
        leases.0.insert(id.to_owned(), workspace);
        Ok(())
    }

    pub fn release_helper_workspace(&self, id: &str) -> Result<(), String> {
        let mut leases = self.0.workspaces.lock().unwrap();
        if !leases.0.contains_key(id) {
            return Err("Helper workspace lease is missing".into());
        }
        let runs = self.0.runs.lock().unwrap();
        if runs.values().any(|run| {
            run.helper_lease_id.as_deref() == Some(id)
                && run.view.lock().unwrap().finished.is_none()
        }) {
            return Err(
                "Cannot release a helper workspace while its native process is active or stopping"
                    .into(),
            );
        }
        leases.0.remove(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn leases_cover_parents_children_symlinks_and_idle_review_window() {
        let root = tempfile::tempdir().unwrap();
        let child = root.path().join("child");
        std::fs::create_dir(&child).unwrap();
        let service = Service::for_test(root.path());
        service.acquire_helper_workspace(&child, "helper").unwrap();
        let held = service.0.workspaces.lock().unwrap();
        assert!(
            held.admit(&Workspace::resolve(root.path(), &[]).unwrap(), None)
                .is_err()
        );
        assert!(
            held.admit(&Workspace::resolve(&child, &[]).unwrap(), None)
                .is_err()
        );
        assert!(
            held.admit(&Workspace::resolve(&child, &[]).unwrap(), Some("helper"))
                .is_ok()
        );
        assert!(
            held.admit(
                &Workspace::resolve(root.path(), &[]).unwrap(),
                Some("unknown")
            )
            .is_err()
        );
        #[cfg(unix)]
        {
            let alias = root.path().join("alias");
            std::os::unix::fs::symlink(&child, &alias).unwrap();
            assert!(
                held.admit(&Workspace::resolve(&alias, &[]).unwrap(), None)
                    .is_err()
            );
        }
        drop(held);
        assert!(!service.reserve_update_restart());
        assert!(
            service
                .acquire_helper_workspace(root.path(), "other")
                .is_err()
        );
        service.release_helper_workspace("helper").unwrap();
        service
            .acquire_helper_workspace(root.path(), "other")
            .unwrap();
    }

    #[test]
    fn git_siblings_and_linked_worktrees_share_ownership() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "-q"]);
        git(
            root.path(),
            &[
                "-c",
                "user.name=Naro",
                "-c",
                "user.email=naro@example.invalid",
                "commit",
                "--allow-empty",
                "-qm",
                "fixture",
            ],
        );
        for dir in ["a", "b"] {
            std::fs::create_dir(root.path().join(dir)).unwrap();
        }
        let service = Service::for_test(root.path());
        service
            .acquire_helper_workspace(&root.path().join("a"), "helper")
            .unwrap();
        assert!(
            service
                .acquire_helper_workspace(&root.path().join("b"), "other")
                .is_err()
        );
        let linked = tempfile::tempdir().unwrap();
        let tree = linked.path().join("tree");
        git(
            root.path(),
            &["worktree", "add", "--detach", tree.to_str().unwrap()],
        );
        assert!(service.acquire_helper_workspace(&tree, "other").is_err());
    }
}
