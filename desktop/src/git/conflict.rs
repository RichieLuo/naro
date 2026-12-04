use super::{RunOptions, format_git_error, run_git};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_CONFLICT_BYTES: usize = 128 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitConflict {
    pub revision: String,
    pub ours: Option<ConflictSide>,
    pub theirs: Option<ConflictSide>,
    pub working: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictSide {
    pub text: Option<String>,
    pub selectable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConflictResolution {
    Ours,
    Theirs,
    Edited { text: String },
    WorkingTree,
}

struct IndexSide {
    mode: String,
    object: String,
}

struct ConflictState {
    ours: Option<IndexSide>,
    theirs: Option<IndexSide>,
    working: Option<WorkingFile>,
    revision: String,
}

struct WorkingFile {
    path: PathBuf,
    metadata: Metadata,
    text: String,
}

fn inspect(root: &Path, path: &str) -> Result<ConflictState, String> {
    let index = run_git(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--unmerged",
            "-z",
            "--",
            path,
        ],
        RunOptions::read_only(),
    )?;
    if !index.success {
        return Err(format_git_error("无法读取冲突状态", &index));
    }
    let mut ours = None;
    let mut theirs = None;
    for record in index
        .stdout
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let separator = record
            .iter()
            .position(|&byte| byte == b'\t')
            .ok_or("无法读取冲突状态。")?;
        let (header, entry_path) = (&record[..separator], &record[separator + 1..]);
        if entry_path != path.as_bytes() {
            return Err("请选择单个冲突文件。".to_owned());
        }
        let mut fields = std::str::from_utf8(header)
            .map_err(|_| "无法读取冲突状态。")?
            .split_ascii_whitespace();
        let mode = fields.next().ok_or("无法读取冲突状态。")?.to_owned();
        let object = fields.next().ok_or("无法读取冲突状态。")?.to_owned();
        let side = IndexSide { mode, object };
        match fields.next() {
            Some("2") => ours = Some(side),
            Some("3") => theirs = Some(side),
            _ => {}
        }
    }
    if index.stdout.is_empty() {
        return Err("此文件已没有冲突，请刷新。".to_owned());
    }

    let mut revision = Sha256::new();
    revision.update(&index.stdout);
    let working = read_working_file(root, path, &mut revision)?;
    Ok(ConflictState {
        ours,
        theirs,
        working,
        revision: format!("{:x}", revision.finalize()),
    })
}

fn read_working_file(
    root: &Path,
    path: &str,
    revision: &mut Sha256,
) -> Result<Option<WorkingFile>, String> {
    let path = root.join(path);
    let Some(parent) = path.parent().and_then(|parent| parent.canonicalize().ok()) else {
        return Ok(None);
    };
    if !parent.starts_with(root.canonicalize().map_err(|error| error.to_string())?) {
        return Err("路径超出仓库根目录范围。".to_owned());
    }
    let path = parent.join(path.file_name().ok_or("文件路径无效。")?);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    revision.update(metadata.len().to_le_bytes());
    if let Ok(modified) = metadata.modified() {
        revision.update(format!("{modified:?}"));
    }
    if !metadata.is_file() || metadata.len() > MAX_CONFLICT_BYTES as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .and_then(|file| {
            file.take(MAX_CONFLICT_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| error.to_string())?;
    revision.update(&bytes);
    Ok(text(bytes).map(|text| WorkingFile {
        path,
        metadata,
        text,
    }))
}

fn text(bytes: Vec<u8>) -> Option<String> {
    if bytes.len() > MAX_CONFLICT_BYTES || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn read_side(root: &Path, side: IndexSide) -> Result<ConflictSide, String> {
    let selectable = side.mode != "160000";
    let text = if !selectable {
        None
    } else {
        let output = run_git(
            root,
            &["cat-file", "blob", &side.object],
            RunOptions::read_only(),
        )?;
        if !output.success {
            return Err(format_git_error("无法读取冲突版本", &output));
        }
        if output.stdout_truncated {
            None
        } else {
            text(output.stdout)
        }
    };
    Ok(ConflictSide { text, selectable })
}

pub(super) fn read(root: &Path, path: &str) -> Result<GitConflict, String> {
    let state = inspect(root, path)?;
    Ok(GitConflict {
        revision: state.revision,
        ours: state.ours.map(|side| read_side(root, side)).transpose()?,
        theirs: state.theirs.map(|side| read_side(root, side)).transpose()?,
        working: state.working.map(|file| file.text),
    })
}

pub(super) fn resolve(
    root: &Path,
    path: &str,
    revision: &str,
    resolution: &ConflictResolution,
) -> Result<(), String> {
    let state = inspect(root, path)?;
    if state.revision != revision {
        return Err("冲突内容已变化，请刷新后重试。".to_owned());
    }
    let git = |args: &[&str]| {
        let output = run_git(root, args, RunOptions::local_write())?;
        if !output.success {
            return Err(format_git_error("解决冲突失败", &output));
        }
        Ok(())
    };
    match resolution {
        ConflictResolution::Ours | ConflictResolution::Theirs => {
            let (side, flag) = if matches!(resolution, ConflictResolution::Ours) {
                (state.ours, "--ours")
            } else {
                (state.theirs, "--theirs")
            };
            let Some(side) = side else {
                return git(&["--literal-pathspecs", "rm", "-f", "--", path]);
            };
            if side.mode == "160000" {
                return Err("请先在子模块中选定提交，再标记为已解决。".to_owned());
            }
            git(&["--literal-pathspecs", "checkout", flag, "--", path])?;
        }
        ConflictResolution::Edited { text: edited } => {
            let file = state.working.ok_or("当前文件无法在冲突编辑器中保存。")?;
            if edited.len() > MAX_CONFLICT_BYTES || edited.contains('\0') {
                return Err("解决后的文本超出编辑范围。".to_owned());
            }
            let parent = file.path.parent().ok_or("文件路径无效。")?;
            let mut temporary =
                tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
            temporary
                .write_all(edited.as_bytes())
                .map_err(|error| error.to_string())?;
            temporary
                .as_file()
                .set_permissions(file.metadata.permissions())
                .map_err(|error| error.to_string())?;
            temporary
                .persist(file.path)
                .map_err(|error| error.to_string())?;
        }
        ConflictResolution::WorkingTree => {}
    }
    git(&["--literal-pathspecs", "add", "-A", "--", path])
}
