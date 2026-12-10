use super::Provider;
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::time::Duration;

#[cfg(all(test, target_os = "macos"))]
mod tests;
#[cfg(windows)]
mod windows_codex;
#[cfg(all(test, target_os = "windows"))]
mod windows_shim_tests;

/// Upper bound for each serialized CLI frame.
const MAX_INPUT_FRAME: usize = 24 * 1024 * 1024;

/// Resolve known npm packages without passing user input to cmd.exe or a shell.
pub(super) fn cli_command(provider: Provider) -> Result<Command, String> {
    let path = cli_search_path()?;
    let paths = crate::settings::cli_paths()?;
    #[cfg(windows)]
    if provider == Provider::Codex {
        return windows_codex::command(paths.get(&provider).map(Path::new), &path);
    }
    if let Some(executable) = paths.get(&provider) {
        return configured_cli_command(provider, Path::new(executable), path);
    }
    let executable = auto_cli_executable(provider, &path)
        .ok_or("未找到 AI CLI。请安装对应的 CLI，或在 Naro 桌面端设置中填写 CLI 路径。")?;
    command_for_executable(provider, executable, path)
}

pub(super) fn ensure_cli_available(provider: Provider) -> Result<(), String> {
    let path = cli_search_path()?;
    if let Some(executable) = crate::settings::cli_paths()?.get(&provider) {
        return configured_cli_command(provider, Path::new(executable), path).map(|_| ());
    }
    let executable = auto_cli_executable(provider, &path)
        .ok_or("未找到 AI CLI。请安装对应的 CLI，或在 Naro 桌面端设置中填写 CLI 路径。")?;
    if !executable.is_file() {
        return Err("找不到指定的 CLI 文件，请检查路径。".into());
    }
    command_for_executable(provider, executable, path).map(|_| ())
}

/// Return the first automatically resolved CLI path without starting the CLI.
/// Keep the launcher path rather than the command's program (which may be Node.js).
pub fn detected_cli_path(provider: Provider) -> Option<PathBuf> {
    let path = cli_search_path().ok()?;
    #[cfg(windows)]
    if provider == Provider::Codex {
        return windows_codex::detected_path(&path);
    }
    let executable = std::path::absolute(auto_cli_executable(provider, &path)?).ok()?;
    configured_cli_command(provider, &executable, path).ok()?;
    Some(executable)
}

fn auto_cli_executable(provider: Provider, path: &OsStr) -> Option<PathBuf> {
    let name = match provider {
        Provider::Codex => "codex",
        Provider::Claude => "claude",
        Provider::Antigravity => "agy",
        Provider::Grok => "grok",
        Provider::DeepSeek => "dsh",
        Provider::Muse => "muse",
    };
    std::env::var_os(format!("NAROLINK_{}_CLI", name.to_ascii_uppercase()))
        .map(PathBuf::from)
        .or_else(|| {
            if cfg!(windows) && provider == Provider::Muse {
                let home = directories::BaseDirs::new()?;
                let muse_dir = home.data_local_dir().join("Programs").join("muse");
                if let Some(native) = resolve_muse_native_binary(&muse_dir) {
                    return Some(native);
                }
            }
            executable_on_path(name, path)
        })
        .or_else(|| {
            let home = directories::BaseDirs::new()?;
            if cfg!(windows) && provider == Provider::Antigravity {
                return executable_on_path(name, home.data_local_dir().join("agy/bin").as_os_str());
            }
            executable_on_path(name, home.home_dir().join(".local/bin").as_os_str()).or_else(|| {
                (cfg!(windows) && provider == Provider::Grok)
                    .then(|| executable_on_path(name, super::grok::home().join("bin").as_os_str()))
                    .flatten()
            })
        })
}

fn resolve_muse_native_binary(dir: &Path) -> Option<PathBuf> {
    let version_file = dir.join(".muse-version");
    if let Ok(version) = std::fs::read_to_string(&version_file) {
        let trimmed = version.trim();
        if !trimmed.is_empty() && !trimmed.contains(['/', '\\']) {
            let exe = dir.join(format!("muse-bin-{trimmed}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.file_name().and_then(|n| n.to_str()).is_some_and(|name| {
                    name.starts_with("muse-bin-") && name.ends_with(".exe")
                })
        })
        .collect();
    candidates.sort();
    candidates.pop()
}

/// Refresh only known, managed Codex aliases/version paths. Custom paths stay explicit.
pub fn recovered_cli_path(provider: Provider, executable: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    if provider == Provider::Codex {
        return windows_codex::recovered_path(executable, &cli_search_path().ok()?);
    }
    let _ = (provider, executable);
    None
}

pub fn validate_cli_path(provider: Provider, executable: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if provider == Provider::Codex {
        return windows_codex::validate_path(executable, &cli_search_path()?);
    }
    configured_cli_command(provider, executable, cli_search_path()?).map(|_| ())
}

fn configured_cli_command(
    provider: Provider,
    executable: &Path,
    path: OsString,
) -> Result<Command, String> {
    if !executable.is_absolute() {
        return Err("请输入 CLI 可执行文件的绝对路径。".into());
    }
    let metadata = executable
        .metadata()
        .ok()
        .filter(|metadata| metadata.is_file())
        .ok_or("找不到指定的 CLI 文件，请检查路径。")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !javascript_cli(executable) && metadata.permissions().mode() & 0o111 == 0 {
            return Err("指定的 CLI 文件没有执行权限。".into());
        }
    }
    #[cfg(not(unix))]
    let _ = metadata;
    // A CLI installed by a Node version manager may need the node beside it in Finder launches.
    let path = std::env::join_paths(
        executable
            .parent()
            .into_iter()
            .map(Path::to_owned)
            .chain(std::env::split_paths(&path)),
    )
    .unwrap_or(path);
    command_for_executable(provider, executable.to_owned(), path)
}

fn javascript_cli(executable: &Path) -> bool {
    executable
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("js") || ext.eq_ignore_ascii_case("mjs"))
}

fn command_for_executable(
    provider: Provider,
    executable: PathBuf,
    path: OsString,
) -> Result<Command, String> {
    if executable.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("cmd")
            || ext.eq_ignore_ascii_case("bat")
            || cfg!(windows) && ext.eq_ignore_ascii_case("ps1")
    }) || executable.extension().is_none() && cfg!(windows)
    {
        let parent = executable.parent().ok_or("Invalid CLI executable")?;
        if cfg!(windows)
            && provider == Provider::Muse
            && let Some(native) = resolve_muse_native_binary(parent)
        {
            let mut command = Command::new(native);
            command.env("PATH", path);
            return Ok(command);
        }
        let package = match provider {
            Provider::Codex => "node_modules/@openai/codex/bin/codex.js",
            Provider::Claude => "node_modules/@anthropic-ai/claude-code/cli.js",
            Provider::Antigravity => return Err("请选择 Antigravity 的原生 agy.exe 文件".into()),
            Provider::Grok => return Err("请选择 Grok Build 的原生 grok.exe 文件".into()),
            Provider::DeepSeek => "node_modules/@deepseek-ai/dsh/lib/bin.js",
            Provider::Muse => return Err("请选择 Muse Code 的原生 muse-bin-*.exe 或官方安装目录下的 muse.cmd".into()),
        };
        let script = parent.join(package);
        if script.is_file() {
            let node = parent.join("node.exe");
            let node = if node.is_file() {
                node
            } else {
                executable_on_path("node", &path)
                    .ok_or("Node.js is required for this CLI installation")?
            };
            let mut command = Command::new(node);
            command.arg(script).env("PATH", &path);
            return Ok(command);
        }
        // Portable installs expose a small forwarding shim on PATH whose real
        // Node script lives in another tree (for example
        // `%USERPROFILE%\.local\bin\dsh.cmd` -> `~\nodejs24\...\bin.js`).
        // Follow the shim instead of requiring the npm package beside it.
        #[cfg(windows)]
        if let Some(command) = forwarded_shim_command(provider, &executable, parent, &path) {
            return Ok(command);
        }
        return Err("Unsupported CLI shim; choose the native executable or install the standard npm package".into());
    }
    let mut command = if javascript_cli(&executable) {
        let mut command =
            Command::new(executable_on_path("node", &path).ok_or("Node.js is required")?);
        command.arg(executable);
        command
    } else {
        Command::new(executable)
    };
    // npm entrypoints use /usr/bin/env node, and their children need this PATH too.
    command.env("PATH", path);
    Ok(command)
}

#[cfg(windows)]
const SHIM_TEXT_LIMIT: u64 = 256 * 1024;

/// Resolve a Windows forwarding shim to the Node runtime and script it names.
#[cfg(windows)]
fn forwarded_shim_command(
    provider: Provider,
    shim: &Path,
    parent: &Path,
    path: &OsStr,
) -> Option<Command> {
    let text = read_shim_text(shim)?;
    let script = shim_script(provider, &text, parent)?;
    let node = shim_node(&text, parent).or_else(|| node_next_to_install(&script, path))?;
    let mut command = Command::new(node);
    command.arg(script).env("PATH", path);
    Some(command)
}

#[cfg(windows)]
fn read_shim_text(shim: &Path) -> Option<String> {
    let metadata = std::fs::metadata(shim).ok()?;
    if !metadata.is_file() || metadata.len() > SHIM_TEXT_LIMIT {
        return None;
    }
    String::from_utf8(std::fs::read(shim).ok()?).ok()
}

#[cfg(windows)]
fn cli_script_marker(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Codex => Some("node_modules/@openai/codex/bin/codex.js"),
        Provider::Claude => Some("node_modules/@anthropic-ai/claude-code/cli.js"),
        Provider::DeepSeek => Some("node_modules/@deepseek-ai/dsh/lib/bin.js"),
        Provider::Antigravity | Provider::Grok | Provider::Muse => None,
    }
}

#[cfg(windows)]
fn shim_script(provider: Provider, text: &str, parent: &Path) -> Option<PathBuf> {
    let marker = cli_script_marker(provider)?;
    let (start, length) = find_shim_marker(text, marker)?;
    let token = token_around(text, start, length)?;
    let script = expand_shim_token(&token, parent)?;
    script.is_file().then_some(script)
}

/// Locate `marker` while treating `/` and `\` as the same separator.
#[cfg(windows)]
fn find_shim_marker(text: &str, marker: &str) -> Option<(usize, usize)> {
    let haystack = text.replace('/', "\\").to_ascii_lowercase();
    let needle = marker.replace('/', "\\").to_ascii_lowercase();
    haystack.find(&needle).map(|index| (index, needle.len()))
}

/// Return the quoted or delimiter-bounded token that contains `start..start+length`.
#[cfg(windows)]
fn token_around(text: &str, start: usize, length: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let end_of_marker = start.checked_add(length)?.min(bytes.len());
    // Prefer an enclosing double quote so paths may contain spaces.
    if let Some(open) = text.get(..start).and_then(|prefix| prefix.rfind('"'))
        && let Some(close) = text
            .get(end_of_marker..)
            .and_then(|suffix| suffix.find('"'))
    {
        let token = text.get(open + 1..end_of_marker + close)?.trim();
        if !token.is_empty() {
            return Some(token.to_owned());
        }
    }
    let delimiter = |byte: u8| {
        matches!(
            byte,
            b'"' | b'\'' | b' ' | b'\t' | b'\r' | b'\n' | b'=' | b'&' | b'(' | b')' | b'^' | b','
        )
    };
    let begin = (0..start)
        .rev()
        .find(|&index| delimiter(bytes[index]))
        .map_or(0, |index| index + 1);
    let end = (end_of_marker..bytes.len())
        .find(|&index| delimiter(bytes[index]))
        .unwrap_or(bytes.len());
    let token = text.get(begin..end)?.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

/// Expand batch-file references to the shim's own folder (`%dp0%`, `%~dp0%`).
#[cfg(windows)]
fn expand_shim_token(token: &str, parent: &Path) -> Option<PathBuf> {
    let mut value = token.trim().trim_matches('"').to_owned();
    let parent = parent.to_string_lossy();
    for needle in ["%~dp0%", "%dp0%", "%~dp0"] {
        if let Some(index) = value
            .to_ascii_lowercase()
            .find(&needle.to_ascii_lowercase())
        {
            value.replace_range(index..index + needle.len(), &parent);
        }
    }
    let path = PathBuf::from(value.replace('/', "\\"));
    path.is_absolute().then_some(path)
}

#[cfg(windows)]
fn shim_node(text: &str, parent: &Path) -> Option<PathBuf> {
    let haystack = text.replace('/', "\\").to_ascii_lowercase();
    let needle = "node.exe";
    let mut search = 0;
    while let Some(relative) = haystack[search..].find(needle) {
        let index = search + relative;
        if let Some(token) = token_around(text, index, needle.len())
            && let Some(path) = expand_shim_token(&token, parent)
            && path.is_file()
        {
            return Some(path);
        }
        search = index + needle.len();
    }
    None
}

/// Fall back to a `node.exe` beside the `node_modules` tree that holds the script.
#[cfg(windows)]
fn node_next_to_install(script: &Path, path: &OsStr) -> Option<PathBuf> {
    let mut current = script.parent();
    while let Some(directory) = current {
        if directory
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("node_modules"))
        {
            if let Some(root) = directory.parent() {
                let node = root.join("node.exe");
                if node.is_file() {
                    return Some(node);
                }
            }
            break;
        }
        current = directory.parent();
    }
    executable_on_path("node", path)
}

fn cli_search_path() -> Result<OsString, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    #[cfg(target_os = "macos")]
    {
        let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_owned());
        macos_cli_search_path(&path, home.as_deref())
            .map_err(|_| "无法设置 AI CLI 的可执行文件搜索路径".into())
    }
    #[cfg(not(target_os = "macos"))]
    Ok(path)
}

#[cfg(target_os = "macos")]
fn macos_cli_search_path(
    path: &OsStr,
    home: Option<&Path>,
) -> Result<OsString, std::env::JoinPathsError> {
    // Finder/direct launches may only inherit system directories. Do not run
    // shell startup files or change the application's process-wide environment.
    let mut paths: Vec<PathBuf> = if path.is_empty() {
        Vec::new()
    } else {
        std::env::split_paths(path).collect()
    };
    let fallback = home.map(|home| home.join(".local/bin")).into_iter().chain(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/bin",
            "/usr/sbin",
            "/sbin",
        ]
        .into_iter()
        .map(PathBuf::from),
    );
    for directory in fallback {
        if !paths.contains(&directory) {
            paths.push(directory);
        }
    }
    std::env::join_paths(paths)
}

fn executable_on_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd", ""]
    } else {
        &[""]
    };
    std::env::split_paths(path)
        .flat_map(|dir| {
            extensions.iter().map(move |extension| {
                dir.join(if extension.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name}.{extension}")
                })
            })
        })
        .find(|candidate| candidate.is_file())
}

#[cfg(windows)]
fn windows_file_id(path: &Path) -> Option<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let file = std::fs::File::open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The file owns the live handle and the API writes into the initialized struct.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    Some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

#[derive(Clone, Copy)]
enum WindowsConsole {
    Hidden,
    Detached,
}

fn spawn_raw(
    command: &mut Command,
    cwd: &Path,
    windows_console: WindowsConsole,
) -> Result<Child, String> {
    if let Some(proxy) = crate::settings::cli_proxy()? {
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            command.env(key, proxy.as_str());
        }
        let mut bypass = "localhost,127.0.0.1,::1,[::1]".to_owned();
        if let Some(existing) = ["no_proxy", "NO_PROXY"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|value| !value.trim().is_empty())
        {
            bypass.push(',');
            bypass.push_str(existing.trim());
        }
        command.env("NO_PROXY", &bypass).env("no_proxy", &bypass);
    }
    command
        .current_dir(cwd)
        .env_remove("NAROLINK_RELAY_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, DETACHED_PROCESS};
        // CREATE_NO_WINDOW still allocates a console. For pipe-only calls,
        // DETACHED_PROCESS avoids starting a console host in the first place.
        command.creation_flags(match windows_console {
            WindowsConsole::Hidden => CREATE_NO_WINDOW,
            WindowsConsole::Detached => DETACHED_PROCESS,
        });
    }
    #[cfg(not(windows))]
    let _ = windows_console;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .spawn()
        .map_err(|_| "Cannot start AI CLI; check executable and working directory".into())
}

pub(super) struct Process {
    child: Child,
    pub writer: SyncSender<Value>,
    pub lines: Receiver<Result<Value, String>>,
    stop: Arc<AtomicBool>,
    _materials_scratch: Option<tempfile::TempDir>,
    #[cfg(windows)]
    _job: WindowsJob,
}
impl Process {
    pub fn spawn(command: &mut Command, cwd: &Path) -> Result<Self, String> {
        Self::with_reader(command, cwd, WindowsConsole::Hidden, read_cli_frame)
    }

    pub fn spawn_detached(command: &mut Command, cwd: &Path) -> Result<Self, String> {
        Self::with_reader(command, cwd, WindowsConsole::Detached, read_cli_frame)
    }

    pub fn spawn_materials(
        command: &mut Command,
        cwd: &Path,
        provider: Provider,
    ) -> Result<Self, String> {
        let scratch = super::materials::isolate(command, cwd, provider)?;
        let mut process = Self::spawn(command, cwd)?;
        process._materials_scratch = Some(scratch);
        Ok(process)
    }

    pub fn json_output(
        command: &mut Command,
        cwd: &Path,
        timeout: Duration,
    ) -> Result<Value, String> {
        let process = Self::with_reader(command, cwd, WindowsConsole::Hidden, |reader| {
            let mut bytes = Vec::new();
            reader
                .take(4 * 1024 * 1024)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| e.to_string())
        })?;
        super::receive(
            &process,
            &AtomicBool::new(false),
            Some(std::time::Instant::now() + timeout),
        )
    }

    pub fn first_line_detached(
        command: &mut Command,
        cwd: &Path,
        timeout: Duration,
    ) -> Result<String, String> {
        let process = Self::with_reader(command, cwd, WindowsConsole::Detached, |reader| {
            Ok(read_frame_with_limit(reader, 4096)?
                .map(|line| Value::String(String::from_utf8_lossy(&line).trim().to_owned())))
        })?;
        let line = super::receive(
            &process,
            &AtomicBool::new(false),
            Some(std::time::Instant::now() + timeout),
        )?;
        line.as_str()
            .map(str::to_owned)
            .ok_or_else(|| "CLI 未返回文本".into())
    }

    fn with_reader(
        command: &mut Command,
        cwd: &Path,
        windows_console: WindowsConsole,
        mut read: impl FnMut(&mut BufReader<std::process::ChildStdout>) -> Result<Option<Value>, String>
        + Send
        + 'static,
    ) -> Result<Self, String> {
        let mut child = spawn_raw(command, cwd, windows_console)?;
        #[cfg(windows)]
        let job = match WindowsJob::attach(&child) {
            Ok(job) => job,
            Err(error) => {
                kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let mut stdin = child.stdin.take().ok_or("Cannot open CLI input")?;
        let stdout = child.stdout.take().ok_or("Cannot open CLI output")?;
        let stop = Arc::new(AtomicBool::new(false));
        let writer_stop = stop.clone();
        let (writer, writes) = mpsc::sync_channel::<Value>(64);
        let (tx, lines) = mpsc::sync_channel(8);
        let write_errors = tx.clone();
        std::thread::spawn(move || {
            while !writer_stop.load(Ordering::Acquire) {
                match writes.recv_timeout(Duration::from_millis(50)) {
                    Ok(value) => {
                        let mut bytes = match encode_input(&value) {
                            Ok(bytes) => bytes,
                            Err(error) => {
                                let _ = write_errors.send(Err(error));
                                break;
                            }
                        };
                        bytes.push(b'\n');
                        if stdin.write_all(&bytes).and_then(|_| stdin.flush()).is_err() {
                            let _ = write_errors.send(Err("Cannot write AI CLI input".into()));
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
            }
        });
        let reader_stop = stop.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                if reader_stop.load(Ordering::Acquire) {
                    break;
                }
                let result = read(&mut reader);
                match result {
                    Ok(Some(value)) => {
                        if tx.send(Ok(value)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => {
                        // The writer also owns a sender for write failures; EOF
                        // must be explicit or its sender would hide disconnection.
                        let _ =
                            tx.send(Err("AI CLI closed output before completing the turn".into()));
                        break;
                    }
                    Err(error) => {
                        let _ = tx.send(Err(error));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            writer,
            lines,
            stop,
            _materials_scratch: None,
            #[cfg(windows)]
            _job: job,
        })
    }
    pub fn send(&self, value: Value) -> Result<(), String> {
        Self::send_to(&self.writer, value)
    }

    pub fn send_to(writer: &SyncSender<Value>, value: Value) -> Result<(), String> {
        // Count serialized bytes (including JSON escapes) before enqueueing. A
        // rejected frame must report an error rather than silently closing stdin.
        validate_input(&value)?;
        writer
            .try_send(value)
            .map_err(|_| "AI CLI input channel is unavailable".into())
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        kill_tree(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Preflight without allocating another copy of a potentially large image frame.
struct FrameSize {
    bytes: usize,
    limit: usize,
}
impl Write for FrameSize {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes) {
            return Err(std::io::Error::other("AI frame exceeded the size limit"));
        }
        self.bytes += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn validate_input(value: &Value) -> Result<(), String> {
    serde_json::to_writer(
        &mut FrameSize {
            bytes: 0,
            limit: MAX_INPUT_FRAME,
        },
        value,
    )
    .map_err(|_| "AI CLI input exceeded the size limit".into())
}
fn encode_input(value: &Value) -> Result<Vec<u8>, String> {
    // The writer channel also accepts small cancellation frames directly.
    // Validate here as well so even these cannot silently close the pipe.
    validate_input(value)?;
    serde_json::to_vec(value).map_err(|_| "Cannot encode AI CLI input".into())
}

/// Read a bounded JSON Lines frame from a local CLI.
fn read_cli_frame(reader: &mut impl BufRead) -> Result<Option<Value>, String> {
    let Some(bytes) = read_frame_with_limit(reader, MAX_INPUT_FRAME)? else {
        return Ok(None);
    };
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "AI CLI emitted invalid JSON".to_owned())?;
    Ok(Some(value))
}

fn read_frame_with_limit(
    reader: &mut impl BufRead,
    limit: usize,
) -> Result<Option<Vec<u8>>, String> {
    let mut bytes = Vec::new();
    let n = reader
        .take((limit + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| "Cannot read AI stream")?;
    if n == 0 {
        return Ok(None);
    }
    if n > limit {
        return Err("AI stream frame exceeded the size limit".into());
    }
    Ok(Some(bytes))
}
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::DETACHED_PROCESS;
        let _ = Command::new("taskkill.exe")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(DETACHED_PROCESS)
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}
#[cfg(windows)]
struct WindowsJob(std::os::windows::io::OwnedHandle);
#[cfg(windows)]
impl WindowsJob {
    fn attach(child: &Child) -> Result<Self, String> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::*;
        // SAFETY: A non-null job handle is ours to close. Child owns its process handle,
        // and the zero-initialized limit structure is passed with its exact size.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err("Cannot create AI process isolation job".into());
            }
            let job = Self(OwnedHandle::from_raw_handle(handle));
            let handle = job.0.as_raw_handle();
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of_val(&limits) as u32,
            ) == 0
                || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0
            {
                return Err("Cannot isolate AI process tree; refusing unsafe startup".into());
            }
            Ok(job)
        }
    }
}
