use super::{GitDiffScope, GitOutput, RunOptions, diff_file, run_git, validate_rel_path};
use sha2::{Digest, Sha256};

// A partial patch is valid only for an ordinary, single-file content change.
// Exclude mode changes, adds/deletes, renames, and combined conflict patches.
fn split_patch(patch: &str) -> Option<(&str, Vec<&str>)> {
    let mut lines = patch.split('\n');
    let file = lines.next()?;
    let mode = lines.next()?.strip_prefix("index ")?.rsplit_once(' ')?.1;
    let old_path = lines.next()?;
    let new_path = lines.next()?;
    if !file.starts_with("diff --git ")
        || !matches!(mode, "100644" | "100755")
        || !(old_path.starts_with("--- a/") || old_path.starts_with("--- \"a/"))
        || !(new_path.starts_with("+++ b/") || new_path.starts_with("+++ \"b/"))
        || !lines.next()?.starts_with("@@ -")
        || patch.contains("\ndiff --git ")
    {
        return None;
    }
    let mut offsets = patch
        .match_indices("\n@@ -")
        .map(|(offset, _)| offset + 1)
        .peekable();
    let header = &patch[..*offsets.peek()?];
    let mut hunks = Vec::new();
    while let Some(start) = offsets.next() {
        hunks.push(&patch[start..offsets.peek().copied().unwrap_or(patch.len())]);
    }
    Some((header, hunks))
}

pub(super) fn ids(patch: &str) -> Vec<String> {
    let Some((_, hunks)) = split_patch(patch) else {
        return Vec::new();
    };
    let hash = format!("{:x}", Sha256::digest(patch.as_bytes()));
    (0..hunks.len())
        .map(|index| format!("{hash}:{index}"))
        .collect()
}

pub(super) fn apply(
    root: &std::path::Path,
    path: &str,
    scope: GitDiffScope,
    hunk: &str,
) -> Result<GitOutput, String> {
    let cached = match scope {
        GitDiffScope::Staged => true,
        GitDiffScope::Unstaged => false,
        _ => return Err("此差异不支持按区块暂存。".to_owned()),
    };
    let stale = || "差异已变化，请刷新后重试。".to_owned();
    let diff = diff_file(root, &validate_rel_path(path)?, cached, false)?;
    let index = diff
        .hunks
        .iter()
        .position(|id| id == hunk)
        .ok_or_else(stale)?;
    let (header, hunks) = split_patch(&diff.diff).ok_or_else(stale)?;
    let mut args = vec![
        "-c",
        "apply.ignoreWhitespace=no",
        "apply",
        "--cached",
        "--whitespace=nowarn",
    ];
    if cached {
        args.push("--reverse");
    }
    args.push("-");
    let mut options = RunOptions::local_write();
    // Git applies the reviewed bytes to the index atomically; it never writes
    // the working file. Preserve CRLF and missing-newline markers in the patch.
    let mut patch = header.as_bytes().to_vec();
    patch.extend_from_slice(hunks[index].as_bytes());
    options.stdin = Some(patch);
    run_git(root, &args, options)
}
