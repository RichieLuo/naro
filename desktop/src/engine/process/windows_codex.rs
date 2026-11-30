//! Resolve a complete Windows Codex installation, never a loose helper from another version.
use super::*;
use std::fs;
use std::io::{Seek, SeekFrom};

const HOST: &str = "codex-code-mode-host.exe";
const RUNNER: &str = "codex-command-runner.exe";
const SANDBOX_SETUP: &str = "codex-windows-sandbox-setup.exe";
const PACKAGE_FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";
const NOT_FOUND: &str = "未找到完整的 Codex 安装。请安装或修复 Codex CLI 或 Codex 桌面应用，Naro 会自动查找，无需手动定位内部文件。";

struct Discovery {
    path: OsString,
    home: PathBuf,
    local: PathBuf,
    npm: PathBuf,
    code_home: PathBuf,
    desktop_packages: Vec<PathBuf>,
}

impl Discovery {
    fn current(path: &OsStr) -> Option<Self> {
        let dirs = directories::BaseDirs::new()?;
        Some(Self {
            path: path.to_owned(),
            home: dirs.home_dir().to_owned(),
            local: dirs.data_local_dir().to_owned(),
            npm: dirs.data_dir().join("npm"),
            code_home: std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| dirs.home_dir().join(".codex")),
            desktop_packages: registered_desktop_packages(),
        })
    }

    fn candidates(&self) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        for dir in std::env::split_paths(&self.path).filter(|dir| dir.is_absolute()) {
            candidates.extend(["codex.exe", "codex.cmd", "codex"].map(|name| dir.join(name)));
        }
        candidates.push(self.home.join(".local/bin/codex.exe"));
        // npm can be absent from a GUI process's inherited PATH. The shim can
        // also use a Node runtime beside it when that runtime is not on PATH.
        candidates.push(self.npm.join("codex.cmd"));
        candidates.push(self.npm.join("node_modules/@openai/codex/bin/codex.js"));
        candidates.extend(
            newest_directories(&self.code_home.join("packages/standalone/releases"))
                .into_iter()
                .flat_map(|dir| [dir.join("bin/codex.exe"), dir.join("codex.exe")]),
        );
        // Ask Windows for this user's registered package, not a hard-coded version
        // or a scan of WindowsApps (which is normally not listable).
        candidates.extend(
            self.desktop_packages
                .iter()
                .map(|root| root.join("app/resources/codex.exe")),
        );
        candidates.extend(
            newest_directories(&self.local.join("OpenAI/Codex/bin"))
                .into_iter()
                .map(|dir| dir.join("codex.exe")),
        );
        candidates
    }

    fn find(&self, candidates: &[PathBuf]) -> Option<PathBuf> {
        candidates
            .iter()
            .filter(|candidate| candidate.is_file())
            .find_map(|candidate| self.resolve(candidate, candidates).ok())
    }

    fn select(
        &self,
        configured: Option<&Path>,
        override_path: Option<&Path>,
    ) -> Result<PathBuf, String> {
        let candidates = self.candidates();
        if let Some(preferred) = configured {
            match self.resolve(preferred, &candidates) {
                Ok(executable) => return Ok(executable),
                Err(error) if !self.managed_path(preferred) => return Err(error),
                Err(_) => {}
            }
            // Old Naro versions persisted auto-filled aliases and versioned paths.
            // Repair those at launch, without overwriting user settings or masking
            // errors in an arbitrary custom executable.
        }
        if let Some(executable) = override_path {
            return self.resolve(executable, &candidates);
        }
        self.find(&candidates).ok_or_else(|| NOT_FOUND.into())
    }

    fn resolve(&self, launcher: &Path, candidates: &[PathBuf]) -> Result<PathBuf, String> {
        if !launcher.is_absolute() {
            return Err("请输入 CLI 可执行文件的绝对路径。".into());
        }
        if !launcher.is_file() {
            return Err(format!("找不到 Codex 入口：{}。", launcher.display()));
        }
        if launcher
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            if complete_native(launcher) {
                return Ok(launcher.to_owned());
            }
            let target = launcher
                .canonicalize()
                .unwrap_or_else(|_| launcher.to_owned());
            if complete_native(&target) {
                return Ok(target);
            }
            // A hard link does not canonicalize to its installation directory.
            // Only relocate to the same file; never attach another version's host.
            if let Some(id) = windows_file_id(launcher)
                && let Some(target) = candidates.iter().find(|candidate| {
                    windows_file_id(candidate) == Some(id) && complete_native(candidate)
                })
            {
                return Ok(target.to_owned());
            }
            return Err(incomplete(launcher));
        }
        let script = if javascript_cli(launcher) {
            launcher.to_owned()
        } else {
            launcher
                .parent()
                .ok_or_else(|| incomplete(launcher))?
                .join("node_modules/@openai/codex/bin/codex.js")
        };
        if !script.is_file() {
            return Err(incomplete(launcher));
        }
        let canonical = script.canonicalize().unwrap_or_else(|_| script.clone());
        let package = canonical.parent().and_then(Path::parent);
        let manifest = package.and_then(|root| json_file(&root.join("package.json")));
        let is_npm_codex = manifest
            .as_ref()
            .is_some_and(|value| value["name"] == "@openai/codex")
            || package.is_some_and(|root| {
                root.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("codex"))
                    && root
                        .parent()
                        .and_then(Path::file_name)
                        .is_some_and(|name| name.eq_ignore_ascii_case("@openai"))
            });
        // Use the architecture of the actual Node runtime, not Naro's architecture:
        // x64 Naro can run under emulation alongside native ARM64 Node.
        let command = configured_cli_command(Provider::Codex, launcher, self.path.clone())?;
        if is_npm_codex {
            let root = package.unwrap();
            if !manifest.is_some_and(|value| value["name"] == "@openai/codex") {
                return Err(incomplete(launcher));
            }
            let (platform, target) = match pe_machine(Path::new(command.get_program())) {
                Some(0x8664) => ("codex-win32-x64", "x86_64-pc-windows-msvc"),
                Some(0xaa64) => ("codex-win32-arm64", "aarch64-pc-windows-msvc"),
                _ => return Err(incomplete(launcher)),
            };
            // Match Node's ancestor node_modules lookup, including hoisted packages.
            // Invalid platform metadata makes the official shim use its vendor fallback.
            let vendor = root
                .ancestors()
                .map(|dir| dir.join("node_modules/@openai").join(platform))
                .find(|dir| dir.join("package.json").is_file())
                .filter(|dir| json_file(&dir.join("package.json")).is_some())
                .map(|dir| dir.join("vendor"))
                .unwrap_or_else(|| root.join("vendor"));
            if !complete_native(&vendor.join(target).join("bin/codex.exe")) {
                return Err(incomplete(launcher));
            }
        } else if !javascript_cli(launcher) {
            return Err(incomplete(launcher));
        }
        // Preserve the npm launcher and its package-management environment. Explicit
        // custom JS adapters remain supported; their dependency layout is their own.
        Ok(launcher.to_owned())
    }

    fn managed_path(&self, path: &Path) -> bool {
        same_path(path, &self.home.join(".local/bin/codex.exe"))
            || ["codex", "codex.cmd", "codex.ps1"]
                .iter()
                .any(|name| same_path(path, &self.npm.join(name)))
            || within(path, &self.npm.join("node_modules/@openai/codex"))
            || within(path, &self.local.join("OpenAI/Codex/bin"))
            || within(path, &self.code_home.join("packages/standalone/releases"))
            || desktop_version_path(path)
    }
}

pub(super) fn command(configured: Option<&Path>, path: &OsStr) -> Result<Command, String> {
    let discovery = Discovery::current(path).ok_or(NOT_FOUND)?;
    let override_path = std::env::var_os("NAROLINK_CODEX_CLI").map(PathBuf::from);
    let executable = discovery.select(configured, override_path.as_deref())?;
    configured_cli_command(Provider::Codex, &executable, path.to_owned())
}

pub(super) fn detected_path(path: &OsStr) -> Option<PathBuf> {
    let discovery = Discovery::current(path)?;
    let override_path = std::env::var_os("NAROLINK_CODEX_CLI").map(PathBuf::from);
    discovery.select(None, override_path.as_deref()).ok()
}

pub(super) fn recovered_path(executable: &Path, path: &OsStr) -> Option<PathBuf> {
    let discovery = Discovery::current(path)?;
    if !discovery.managed_path(executable) {
        return None;
    }
    let resolved = discovery.select(Some(executable), None).ok()?;
    (!same_path(executable, &resolved)).then_some(resolved)
}

pub(super) fn validate_path(executable: &Path, path: &OsStr) -> Result<(), String> {
    let discovery = Discovery::current(path).ok_or(NOT_FOUND)?;
    let resolved = discovery.resolve(executable, &discovery.candidates())?;
    configured_cli_command(Provider::Codex, &resolved, path.to_owned()).map(|_| ())
}

fn incomplete(path: &Path) -> String {
    format!(
        "Codex 安装不完整或文件损坏：{}。需要同一安装内的主程序、code-mode host 和 Windows 运行组件；请修复安装，不要单独复制 helper。",
        path.display()
    )
}

fn complete_native(executable: &Path) -> bool {
    if !pe_executable(executable) {
        return false;
    }
    let Some(bin) = executable.parent() else {
        return false;
    };
    let package = if bin
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("bin"))
    {
        bin.parent()
            .filter(|dir| dir.join("codex-package.json").is_file())
    } else {
        Some(bin).filter(|dir| dir.join("codex-package.json").is_file())
    };
    let resources = package.map(|dir| dir.join("codex-resources"));
    [HOST, RUNNER, SANDBOX_SETUP].iter().all(|name| {
        // This is the same resource-first, sibling-second layout used by Codex.
        let resource = resources.as_ref().map(|dir| dir.join(name));
        let helper = resource
            .filter(|file| file.is_file())
            .unwrap_or_else(|| bin.join(name));
        pe_executable(&helper)
    })
}

fn json_file(path: &Path) -> Option<Value> {
    let file = fs::File::open(path).ok()?;
    // Package manifests are small; don't load an arbitrary large file at discovery.
    if file.metadata().ok()?.len() > 1024 * 1024 {
        return None;
    }
    serde_json::from_reader(file).ok().filter(Value::is_object)
}

/// Reject partial npm downloads as well as missing files, without executing them.
fn pe_executable(path: &Path) -> bool {
    pe_machine(path).is_some()
}

fn pe_machine(path: &Path) -> Option<u16> {
    let mut file = fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut dos = [0; 64];
    file.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let offset = u32::from_le_bytes(dos[60..64].try_into().ok()?) as u64;
    if offset.checked_add(24)? > length {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut pe = [0; 24];
    file.read_exact(&mut pe).ok()?;
    if &pe[..4] != b"PE\0\0" {
        return None;
    }
    let count = u16::from_le_bytes(pe[6..8].try_into().ok()?) as usize;
    let optional = u16::from_le_bytes(pe[20..22].try_into().ok()?) as u64;
    if count == 0 || count > 96 || offset + 24 + optional + count as u64 * 40 > length {
        return None;
    }
    file.seek(SeekFrom::Start(offset + 24 + optional)).ok()?;
    for _ in 0..count {
        let mut section = [0; 40];
        file.read_exact(&mut section).ok()?;
        let size = u32::from_le_bytes(section[16..20].try_into().ok()?) as u64;
        let start = u32::from_le_bytes(section[20..24].try_into().ok()?) as u64;
        if start + size > length {
            return None;
        }
    }
    Some(u16::from_le_bytes(pe[4..6].try_into().ok()?))
}

fn desktop_version_path(path: &Path) -> bool {
    let Some(resources) = path.parent() else {
        return false;
    };
    let Some(app) = resources.parent() else {
        return false;
    };
    let Some(package) = app.parent() else {
        return false;
    };
    if !path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("codex.exe"))
        || !resources
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("resources"))
        || !app
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("app"))
        || !package
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.eq_ignore_ascii_case("WindowsApps"))
    {
        return false;
    }
    let Some(name) = package.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    let parts: Vec<_> = name.split('_').collect();
    parts.len() == 5
        && parts[0].eq_ignore_ascii_case("OpenAI.Codex")
        && parts[1].split('.').count() == 4
        && parts[1].split('.').all(|part| part.parse::<u16>().is_ok())
        && ["x64", "arm64", "x86"]
            .iter()
            .any(|arch| parts[2].eq_ignore_ascii_case(arch))
        && parts[3].is_empty()
        && parts[4].eq_ignore_ascii_case("2p2nqsd0c76g0")
}

fn same_path(left: &Path, right: &Path) -> bool {
    left.components().count() == right.components().count() && within(left, right)
}

fn within(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().all(|expected| {
        parts
            .next()
            .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case(expected.as_os_str()))
    })
}

fn newest_directories(root: &Path) -> Vec<PathBuf> {
    let mut directories: Vec<_> = root
        .read_dir()
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| {
            let modified = entry.metadata().ok().and_then(|meta| meta.modified().ok());
            (modified, entry.path())
        })
        .collect();
    directories.sort_by(|left, right| right.cmp(left));
    directories.into_iter().map(|(_, path)| path).collect()
}

fn registered_desktop_packages() -> Vec<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
    use windows_sys::Win32::Storage::Packaging::Appx::{
        GetPackagePathByFullName, GetPackagesByPackageFamily,
    };

    let family: Vec<u16> = OsStr::new(PACKAGE_FAMILY)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut count = 0;
    let mut size = 0;
    // SAFETY: The first calls request lengths; the second calls provide owned
    // buffers of those lengths. Returned name pointers live within `buffer`.
    unsafe {
        if GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
        ) != ERROR_INSUFFICIENT_BUFFER
            || count == 0
            || count > 128
            || size > 1024 * 1024
        {
            return Vec::new();
        }
        let mut names = vec![std::ptr::null_mut(); count as usize];
        let mut buffer = vec![0u16; size as usize];
        if GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut size,
            buffer.as_mut_ptr(),
        ) != ERROR_SUCCESS
        {
            return Vec::new();
        }
        let mut packages = Vec::new();
        for name in names.into_iter().take(count as usize) {
            let mut length = 0;
            if GetPackagePathByFullName(name, &mut length, std::ptr::null_mut())
                != ERROR_INSUFFICIENT_BUFFER
                || length > 32768
            {
                continue;
            }
            let mut path = vec![0u16; length as usize];
            if GetPackagePathByFullName(name, &mut length, path.as_mut_ptr()) == ERROR_SUCCESS {
                let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
                packages.push(PathBuf::from(OsString::from_wide(&path[..end])));
            }
        }
        // Numeric MSIX versions, not lexical ordering (e.g. 26.9 vs 26.10).
        packages.sort_by_cached_key(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            std::cmp::Reverse(
                name.split('_')
                    .nth(1)
                    .unwrap_or_default()
                    .split('.')
                    .filter_map(|part| part.parse::<u64>().ok())
                    .collect::<Vec<_>>(),
            )
        });
        packages
    }
}

#[cfg(test)]
mod tests;
