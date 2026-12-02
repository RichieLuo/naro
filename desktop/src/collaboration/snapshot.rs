//! Working-copy snapshots. Never mutates Git's index or working tree.
#[cfg(test)]
mod tests;
use super::model::{FileDiff, id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
const FILE_LIMIT: u64 = 256 * 1024;
const TOTAL_LIMIT: usize = 8 * 1024 * 1024;
const FILES_LIMIT: usize = 2048;
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Entry {
    pub hash: Option<String>,
    pub text: Option<String>,
    pub kind: String,
    pub limitation: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Snapshot {
    pub id: String,
    pub root: PathBuf,
    pub files: BTreeMap<String, Entry>,
    pub index_hash: Option<String>,
    #[serde(default)]
    pub staged: BTreeMap<String, Entry>,
    pub limitations: Vec<String>,
}
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(args);
    for (key, _) in std::env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_"))
    {
        command.env_remove(key);
    }
    let out = command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "Git 工作区检查失败：{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(out.stdout)
}
pub fn root(cwd: &Path) -> Result<PathBuf, String> {
    let data = git(cwd, &["rev-parse", "--show-toplevel"])?;
    PathBuf::from(
        String::from_utf8(data)
            .map_err(|_| "Git 路径不是 UTF-8")?
            .trim(),
    )
    .canonicalize()
    .map_err(|e| e.to_string())
}
fn sensitive(path: &str) -> bool {
    path.split('/').any(|part| {
        let p = part.to_ascii_lowercase();
        p == ".env"
            || p.starts_with(".env.") && !p.ends_with(".example") && !p.ends_with(".sample")
            || matches!(
                p.as_str(),
                ".ssh"
                    | ".aws"
                    | ".gnupg"
                    | "credentials"
                    | "credentials.json"
                    | "auth.json"
                    | "id_rsa"
                    | "id_ed25519"
                    | ".npmrc"
                    | ".netrc"
                    | ".git-credentials"
            )
            || p.ends_with(".pem")
            || p.ends_with(".key")
            || p.ends_with(".p12")
            || p.ends_with(".pfx")
            || p.contains("secret")
    })
}
pub(crate) fn secret_content(text: &str) -> bool {
    text.contains("-----BEGIN PRIVATE KEY-----")
        || text.contains("-----BEGIN RSA PRIVATE KEY-----")
        || text.contains("-----BEGIN OPENSSH PRIVATE KEY-----")
        || text.lines().any(|l| {
            let l = l.trim();
            (l.contains("API_KEY=")
                || l.contains("SECRET_ACCESS_KEY=")
                || l.contains("ACCESS_TOKEN="))
                && !l.ends_with('=')
                && !l.contains("example")
                && !l.contains("process.env")
        })
}
fn safe_file(root: &Path, relative: &Path) -> bool {
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return false;
    }
    let mut p = root.to_owned();
    for c in relative.components() {
        p.push(c);
        if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            return false;
        }
    }
    true
}
pub fn capture(cwd: &Path) -> Result<Snapshot, String> {
    let root = root(cwd)?;
    let listed = git(
        &root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let mut names = BTreeSet::new();
    for n in listed.split(|b| *b == 0).filter(|b| !b.is_empty()) {
        names.insert(
            std::str::from_utf8(n)
                .map_err(|_| "工作区包含非 UTF-8 文件名，无法可靠建立帮手基线")?
                .to_owned(),
        );
    }
    if names.len() > FILES_LIMIT {
        return Err(format!(
            "工作区 {} 个文件超出首版快照上限 {FILES_LIMIT}；请缩小受控 Git 项目，不自动截断",
            names.len()
        ));
    }
    let mut files = BTreeMap::new();
    let mut total = 0;
    for name in names {
        let path = root.join(&name);
        if !safe_file(&root, Path::new(&name)) {
            let meta = fs::symlink_metadata(&path).ok();
            let e = if meta.is_some_and(|m| m.file_type().is_symlink()) {
                Entry {
                    hash: fs::read_link(&path)
                        .ok()
                        .map(|s| hash(s.to_string_lossy().as_bytes())),
                    text: None,
                    kind: "symlink".into(),
                    limitation: Some("符号链接仅记录目标指纹，不跟随读取".into()),
                }
            } else {
                Entry {
                    hash: None,
                    text: None,
                    kind: "excluded".into(),
                    limitation: Some("路径经过符号链接或超出工作区，未读取".into()),
                }
            };
            files.insert(name, e);
            continue;
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        };
        if !meta.is_file() {
            files.insert(
                name,
                Entry {
                    hash: None,
                    text: None,
                    kind: "special".into(),
                    limitation: Some("目录、子模块或特殊文件未快照".into()),
                },
            );
            continue;
        }
        if sensitive(&name) {
            // Do not read secret file contents even to compute a fingerprint.
            files.insert(
                name,
                Entry {
                    hash: Some(hash(
                        format!("{}:{:?}", meta.len(), meta.modified()).as_bytes(),
                    )),
                    text: None,
                    kind: "sensitive".into(),
                    limitation: Some(
                        "敏感路径已排除内容；仅保存大小/mtime指纹，不能用于内容验收".into(),
                    ),
                },
            );
            continue;
        }
        if meta.len() > FILE_LIMIT {
            files.insert(
                name,
                Entry {
                    hash: Some(hash(
                        format!("{}:{:?}", meta.len(), meta.modified()).as_bytes(),
                    )),
                    text: None,
                    kind: "oversized".into(),
                    limitation: Some(format!(
                        "文件超过 {FILE_LIMIT} 字节，未保存内容；仅元数据指纹"
                    )),
                },
            );
            continue;
        }
        if total + meta.len() as usize > TOTAL_LIMIT {
            return Err("工作副本快照超过 8 MiB；未保存不完整基线，请缩小项目".into());
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options
            .open(&path)
            .map_err(|e| format!("无法安全读取 {name}: {e}"))?;
        let before = file.metadata().map_err(|e| e.to_string())?;
        use std::io::Read;
        let mut data = Vec::new();
        file.take(FILE_LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        let after = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if data.len() as u64 > FILE_LIMIT
            || after.file_type().is_symlink()
            || before.len() != after.len()
            || before.modified().ok() != after.modified().ok()
        {
            return Err(format!(
                "建立基线时 {name} 正被外部修改或替换，拒绝保存不一致材料"
            ));
        }
        total += data.len();
        let fingerprint = Some(hash(&data));
        let (text, kind, limitation) = match String::from_utf8(data) {
            Ok(t) if !t.contains('\0') && !secret_content(&t) => (Some(t), "text", None),
            Ok(t) if secret_content(&t) => (
                None,
                "sensitive",
                Some("检测到潜在凭据，内容未保存或传给模型".into()),
            ),
            _ => (
                None,
                "binary",
                Some("二进制文件仅保存 SHA-256，不能进行内容审查".into()),
            ),
        };
        files.insert(
            name,
            Entry {
                hash: fingerprint,
                text,
                kind: kind.into(),
                limitation,
            },
        );
    }
    let index = git(&root, &["rev-parse", "--git-path", "index"])?;
    let index = PathBuf::from(String::from_utf8(index).map_err(|_| "索引路径无效")?.trim());
    let index = if index.is_absolute() {
        index
    } else {
        root.join(index)
    };
    // Keep safe staged content separately: HEAD alone cannot represent the user's index.
    let mut staged = BTreeMap::new();
    let entries = git(&root, &["ls-files", "--stage", "-z"])?;
    for raw in entries.split(|b| *b == 0).filter(|b| !b.is_empty()) {
        let raw = std::str::from_utf8(raw).map_err(|_| "索引路径不是UTF-8")?;
        let Some((meta, name)) = raw.split_once('\t') else {
            continue;
        };
        let fields: Vec<_> = meta.split_whitespace().collect();
        if fields.len() != 3 {
            continue;
        }
        if fields[2] != "0" {
            return Err("Git 索引存在未解决合并冲突，请先明确处理；团队不会自动更改索引".into());
        }
        if sensitive(name) {
            continue;
        }
        let oid = fields[1];
        if fields[0] != "100644" && fields[0] != "100755" {
            staged.insert(
                name.into(),
                Entry {
                    hash: Some(oid.into()),
                    text: None,
                    kind: "index_special".into(),
                    limitation: Some("暂存符号链接或子模块仅保存Git对象标识，不跟随读取".into()),
                },
            );
            continue;
        }
        let size = git(&root, &["cat-file", "-s", oid])
            .ok()
            .and_then(|s| String::from_utf8(s).ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        if size.is_none_or(|s| s > FILE_LIMIT) || total + size.unwrap_or(0) as usize > TOTAL_LIMIT {
            staged.insert(
                name.into(),
                Entry {
                    hash: Some(oid.into()),
                    text: None,
                    kind: "index_omitted".into(),
                    limitation: Some("索引内容超过材料上限，仅保留Git对象ID".into()),
                },
            );
            continue;
        }
        let bytes = git(&root, &["cat-file", "blob", oid])?;
        total += bytes.len();
        let fingerprint = hash(&bytes);
        let (text, kind, limitation) = match String::from_utf8(bytes) {
            Ok(t) if !t.contains('\0') && !secret_content(&t) => (Some(t), "text", None),
            _ => (
                None,
                "index_opaque",
                Some("暂存的敏感或二进制内容未保存".into()),
            ),
        };
        staged.insert(
            name.into(),
            Entry {
                hash: Some(fingerprint),
                text,
                kind: kind.into(),
                limitation,
            },
        );
    }
    Ok(Snapshot{id:id(),root,files,index_hash:fs::read(index).ok().map(|b|hash(&b)),staged,limitations:vec!["Git 忽略文件不收集；敏感路径/潜在凭据不传给模型。单文件 256 KiB、总文本 8 MiB、2048 文件上限。未追踪的外部进程无法获得排他控制；写入窗口内的归属仅有 CLI 事件和时间边界证据，不等于操作系统级独占。".into()]})
}
pub fn same(a: &Snapshot, b: &Snapshot) -> bool {
    a.index_hash == b.index_hash && changes(a, b).is_empty()
}
pub fn changes(a: &Snapshot, b: &Snapshot) -> Vec<FileDiff> {
    let names: BTreeSet<_> = a.files.keys().chain(b.files.keys()).collect();
    names
        .into_iter()
        .filter_map(|path| {
            let before = a.files.get(path);
            let after = b.files.get(path);
            if before.map(|e| (&e.hash, &e.kind)) == after.map(|e| (&e.hash, &e.kind)) {
                return None;
            }
            let limitations = before
                .and_then(|e| e.limitation.clone())
                .into_iter()
                .chain(after.and_then(|e| e.limitation.clone()))
                .collect();
            Some(FileDiff {
                path: path.clone(),
                before: before.and_then(|e| e.text.clone()),
                after: after.and_then(|e| e.text.clone()),
                before_hash: before.and_then(|e| e.hash.clone()),
                after_hash: after.and_then(|e| e.hash.clone()),
                kind: if before.is_none() {
                    "added"
                } else if after.is_none() {
                    "deleted"
                } else {
                    "modified"
                }
                .into(),
                limitations,
            })
        })
        .collect()
}
pub fn save(dir: &Path, snapshot: &Snapshot) -> Result<(), String> {
    let path = dir.join(format!("{}.json", snapshot.id));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec(snapshot).map_err(|e| e.to_string())?)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    let mut permissions = file.metadata().map_err(|e| e.to_string())?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions).map_err(|e| e.to_string())
}
