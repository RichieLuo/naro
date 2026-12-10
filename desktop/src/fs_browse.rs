//! Remote directory browsing, workspace file search, and configured agent discovery.

use crate::engine::Provider;
use serde::Serialize;
use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

pub const MAX_CONTEXT_FILE_BYTES: u64 = 1024 * 1024;
const MAX_LIST_ENTRIES: usize = 500;
const MAX_SEARCH_ROOTS: usize = 16;
const DEFAULT_SEARCH_LIMIT: usize = 60;
const MAX_SEARCH_LIMIT: usize = 200;
const MAX_SEARCH_VISITED: usize = 15_000;
const MAX_SEARCH_DEPTH: usize = 10;
const SEARCH_BUDGET: Duration = Duration::from_millis(450);

const SKIPPED_SEARCH_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "build",
    "dist",
    ".build",
    "DerivedData",
    "Pods",
    "__pycache__",
    ".venv",
    "venv",
    ".next",
    ".nuxt",
    ".cache",
    ".gradle",
    ".idea",
    ".swiftpm",
    "coverage",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BrowseEntry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub too_large: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BrowseResponse {
    pub path: String,
    pub parent: Option<String>,
    pub home: Option<String>,
    pub entries: Vec<BrowseEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchEntry {
    pub name: String,
    pub path: String,
    pub relative: String,
    pub root: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub too_large: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchResponse {
    pub items: Vec<SearchEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AgentChoice {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub scope: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AgentsResponse {
    pub agents: Vec<AgentChoice>,
}

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_owned())
}

fn validate_absolute_dir(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 || trimmed.chars().any(char::is_control) {
        return Err("文件夹路径无效。".into());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err("需要电脑上的绝对文件夹路径。".into());
    }
    let metadata = fs::metadata(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "文件夹不存在。".to_string()
        } else if error.kind() == std::io::ErrorKind::PermissionDenied {
            "没有权限读取此文件夹。".to_string()
        } else {
            "无法读取此文件夹。".to_string()
        }
    })?;
    if !metadata.is_dir() {
        return Err("目标路径不是文件夹。".into());
    }
    Ok(path)
}

pub fn list_directory(
    path: Option<&str>,
    only_dirs: bool,
    include_hidden: bool,
) -> Result<BrowseResponse, String> {
    let home = home_dir();
    let dir = match path.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => validate_absolute_dir(raw)?,
        None => home
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .ok_or_else(|| "无法确定默认目录。".to_string())?,
    };

    let read = fs::read_dir(&dir).map_err(|error| {
        if error.kind() == std::io::ErrorKind::PermissionDenied {
            "没有权限读取此文件夹。".to_string()
        } else {
            "无法读取此文件夹。".to_string()
        }
    })?;

    let mut entries = Vec::new();
    let mut truncated = false;
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if name == ".git" || name == ".DS_Store" {
            continue;
        }
        if !include_hidden && name.starts_with('.') {
            continue;
        }
        let entry_path = item.path();
        let Ok(metadata) = fs::metadata(&entry_path) else {
            continue;
        };
        let is_dir = metadata.is_dir();
        if only_dirs && !is_dir {
            continue;
        }
        if !is_dir && !metadata.is_file() {
            continue;
        }
        if entries.len() >= MAX_LIST_ENTRIES {
            truncated = true;
            break;
        }
        let size = (!is_dir).then_some(metadata.len());
        let too_large = size.is_some_and(|bytes| bytes > MAX_CONTEXT_FILE_BYTES);
        entries.push(BrowseEntry {
            name,
            path: entry_path.to_string_lossy().into_owned(),
            dir: is_dir,
            size,
            too_large,
        });
    }

    entries.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(BrowseResponse {
        path: dir.to_string_lossy().into_owned(),
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        home: home.map(|p| p.to_string_lossy().into_owned()),
        entries,
        truncated,
    })
}

pub fn search_files(
    raw_roots: &[String],
    query: &str,
    limit: Option<usize>,
) -> Result<SearchResponse, String> {
    let limit = limit
        .unwrap_or(DEFAULT_SEARCH_LIMIT)
        .clamp(1, MAX_SEARCH_LIMIT);

    let mut roots: Vec<(PathBuf, String)> = Vec::new();
    let mut seen_roots = HashSet::new();
    for raw in raw_roots {
        if roots.len() >= MAX_SEARCH_ROOTS {
            break;
        }
        let Ok(dir) = validate_absolute_dir(raw) else {
            continue;
        };
        let canonical = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if seen_roots.insert(canonical) {
            let root_label = dir.to_string_lossy().into_owned();
            roots.push((dir, root_label));
        }
    }

    if roots.is_empty() {
        return Ok(SearchResponse {
            items: Vec::new(),
            truncated: false,
        });
    }

    let trimmed = query.trim();
    let query_lower = trimmed.to_lowercase();
    let tokens: Vec<&str> = query_lower.split_whitespace().collect();
    let include_hidden_dirs = trimmed.contains('.');

    let mut queue: VecDeque<(usize, PathBuf, usize)> = VecDeque::new();
    let mut visited_dirs = HashSet::new();
    for (index, (root, _)) in roots.iter().enumerate() {
        let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        visited_dirs.insert(canonical);
        queue.push_back((index, root.clone(), 0));
    }

    let started = Instant::now();
    let mut visited_entries = 0usize;
    let mut truncated = false;
    let mut scored: Vec<((u8, usize, usize, String), SearchEntry)> = Vec::new();
    let mut seen_files = HashSet::new();

    while let Some((root_index, dir, depth)) = queue.pop_front() {
        if visited_entries >= MAX_SEARCH_VISITED || started.elapsed() >= SEARCH_BUDGET {
            truncated = true;
            break;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let (root_path, root_label) = &roots[root_index];
        let mut child_dirs = Vec::new();
        let mut child_files = Vec::new();

        for item in read.flatten() {
            visited_entries += 1;
            if visited_entries >= MAX_SEARCH_VISITED {
                truncated = true;
                break;
            }
            let name = item.file_name().to_string_lossy().into_owned();
            if name == ".git" || name == ".DS_Store" {
                continue;
            }
            let path = item.path();
            let Ok(file_type) = item.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if depth < MAX_SEARCH_DEPTH
                    && !SKIPPED_SEARCH_DIRS.contains(&name.as_str())
                    && (include_hidden_dirs || !name.starts_with('.'))
                {
                    child_dirs.push((name, path));
                }
            } else if file_type.is_file() {
                let Ok(metadata) = item.metadata() else {
                    continue;
                };
                child_files.push((name, path, metadata.len()));
            }
        }

        child_dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        child_files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));

        for (name, path, size) in child_files {
            let relative = path
                .strip_prefix(root_path)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let full = path.to_string_lossy().into_owned();
            if !seen_files.insert(full.clone()) {
                continue;
            }
            let name_lower = name.to_lowercase();
            let relative_lower = relative.to_lowercase();

            let rank = if tokens.is_empty() {
                0u8
            } else if !tokens.iter().all(|token| relative_lower.contains(token)) {
                continue;
            } else if name_lower == query_lower {
                0
            } else if name_lower.starts_with(&query_lower) {
                1
            } else if name_lower.contains(&query_lower) {
                2
            } else if tokens.iter().all(|token| name_lower.contains(token)) {
                3
            } else {
                4
            };

            let entry = SearchEntry {
                name,
                path: full,
                relative: relative.clone(),
                root: root_label.clone(),
                size,
                too_large: size > MAX_CONTEXT_FILE_BYTES,
            };
            scored.push(((rank, depth, relative.len(), relative_lower), entry));

            if tokens.is_empty() && scored.len() > limit {
                truncated = true;
                break;
            }
        }

        if tokens.is_empty() && scored.len() >= limit {
            break;
        }

        for (_, path) in child_dirs {
            let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if visited_dirs.insert(canonical) {
                queue.push_back((root_index, path, depth + 1));
            }
        }
    }

    scored.sort_by(|a, b| a.0.cmp(&b.0));
    if scored.len() > limit {
        scored.truncate(limit);
        truncated = true;
    }

    Ok(SearchResponse {
        items: scored.into_iter().map(|(_, entry)| entry).collect(),
        truncated,
    })
}

pub fn list_agents(provider: Provider, cwd: Option<&Path>) -> AgentsResponse {
    let mut dirs: Vec<(PathBuf, &'static str)> = Vec::new();
    match provider {
        Provider::Codex => return AgentsResponse { agents: Vec::new() },
        Provider::Claude => {
            if let Some(cwd) = cwd.filter(|path| path.is_absolute() && path.is_dir()) {
                dirs.push((cwd.join(".claude").join("agents"), "project"));
            }
            let config = std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .or_else(|| home_dir().map(|home| home.join(".claude")));
            if let Some(config) = config {
                dirs.push((config.join("agents"), "user"));
            }
        }
        Provider::Grok => {
            if let Some(cwd) = cwd.filter(|path| path.is_absolute() && path.is_dir()) {
                dirs.push((cwd.join(".grok").join("agents"), "project"));
            }
            dirs.push((crate::engine::grok_home().join("agents"), "user"));
        }
        Provider::DeepSeek => {}
        Provider::Muse => {
            if let Some(cwd) = cwd.filter(|path| path.is_absolute() && path.is_dir()) {
                dirs.push((cwd.join(".muse").join("agents"), "project"));
            }
            if let Some(home) = home_dir() {
                dirs.push((home.join(".config").join("muse").join("agents"), "user"));
            }
        }
        Provider::Antigravity => {
            if let Some(cwd) = cwd.filter(|path| path.is_absolute() && path.is_dir()) {
                dirs.push((cwd.join(".agents").join("agents"), "project"));
                dirs.push((cwd.join(".gemini").join("agents"), "project"));
            }
            if let Some(home) = home_dir() {
                dirs.push((home.join(".gemini").join("config").join("agents"), "user"));
                dirs.push((
                    home.join(".gemini").join("antigravity-cli").join("agents"),
                    "user",
                ));
            }
        }
    }

    let mut agents = Vec::new();
    let mut seen = HashSet::new();
    for (dir, scope) in dirs {
        collect_markdown_agents(&dir, scope, &mut seen, &mut agents);
    }

    agents.sort_by(|a, b| {
        (a.scope != "project")
            .cmp(&(b.scope != "project"))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    AgentsResponse { agents }
}

fn collect_markdown_agents(
    dir: &Path,
    scope: &'static str,
    seen: &mut HashSet<String>,
    out: &mut Vec<AgentChoice>,
) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = read
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        })
        .collect();
    files.sort();

    for path in files {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let content = fs::read_to_string(&path).unwrap_or_default();
        let (fm_name, fm_description) = parse_frontmatter(&content);
        let name = fm_name
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| stem.to_string());
        if !valid_agent_name(&name) {
            continue;
        }
        if !seen.insert(name.to_lowercase()) {
            continue;
        }
        out.push(AgentChoice {
            name,
            description: fm_description.unwrap_or_default(),
            scope,
        });
    }
}

fn valid_agent_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('-')
        && !name.chars().any(char::is_control)
}

fn parse_frontmatter(content: &str) -> (Option<String>, Option<String>) {
    let mut lines = content.lines();
    let Some(first) = lines.next() else {
        return (None, None);
    };
    if first.trim() != "---" {
        return (None, None);
    }
    let mut name = None;
    let mut description = None;
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim();
            let cleaned = value
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim()
                .to_string();
            if cleaned.is_empty() || matches!(cleaned.as_str(), ">" | ">-" | "|" | "|-") {
                continue;
            }
            match key {
                "name" if name.is_none() => name = Some(cleaned),
                "description" if description.is_none() => description = Some(cleaned),
                _ => {}
            }
        }
    }
    (name, description)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_directory_sorts_dirs_first_and_marks_large_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join(".git")).unwrap();
        fs::create_dir(root.join(".hidden-dir")).unwrap();
        fs::create_dir(root.join("zeta")).unwrap();
        fs::create_dir(root.join("Alpha")).unwrap();
        fs::write(root.join(".env"), "SECRET=1").unwrap();
        fs::write(root.join("small.txt"), "hello").unwrap();
        fs::write(
            root.join("big.bin"),
            vec![0u8; (MAX_CONTEXT_FILE_BYTES + 1) as usize],
        )
        .unwrap();

        let listed = list_directory(Some(root.to_str().unwrap()), false, false).unwrap();
        let names: Vec<_> = listed.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "zeta", "big.bin", "small.txt"]);
        assert!(listed.entries[0].dir);
        assert!(listed.entries[2].too_large);
        assert!(!listed.entries[3].too_large);

        let only_dirs = list_directory(Some(root.to_str().unwrap()), true, false).unwrap();
        let dir_names: Vec<_> = only_dirs.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(dir_names, ["Alpha", "zeta"]);

        let with_hidden = list_directory(Some(root.to_str().unwrap()), false, true).unwrap();
        let hidden_names: Vec<_> = with_hidden
            .entries
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(
            hidden_names,
            [
                ".hidden-dir",
                "Alpha",
                "zeta",
                ".env",
                "big.bin",
                "small.txt"
            ]
        );
    }

    #[test]
    fn list_directory_rejects_relative_and_parent_paths() {
        assert!(list_directory(Some("relative/path"), false, false).is_err());
        assert!(list_directory(Some("/tmp/../etc"), false, false).is_err());
    }

    #[test]
    fn search_files_ranks_matches_and_skips_build_artifacts() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("src/ui")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::write(root.join("README.md"), "readme").unwrap();
        fs::write(root.join("src/ui/sheets.swift"), "swift").unwrap();
        fs::write(root.join("src/ui/conversation_sheets.swift"), "swift").unwrap();
        fs::write(root.join("node_modules/pkg/sheets.js"), "ignored").unwrap();
        fs::write(root.join("target/debug/sheets.o"), "ignored").unwrap();

        let result = search_files(&[root.to_string_lossy().into_owned()], "sheets", None).unwrap();
        let rels: Vec<_> = result.items.iter().map(|e| e.relative.as_str()).collect();
        assert_eq!(
            rels,
            ["src/ui/sheets.swift", "src/ui/conversation_sheets.swift"]
        );

        let multi = search_files(&[root.to_string_lossy().into_owned()], "src conv", None).unwrap();
        assert_eq!(multi.items.len(), 1);
        assert_eq!(multi.items[0].relative, "src/ui/conversation_sheets.swift");
    }

    #[test]
    fn list_agents_discovers_project_claude_agents_with_frontmatter() {
        let temp = tempfile::tempdir().unwrap();
        let agents_dir = temp.path().join(".claude/agents");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::write(
            agents_dir.join("reviewer.md"),
            "---\nname: code-reviewer\ndescription: \"Reviews pull requests\"\n---\nBody\n",
        )
        .unwrap();
        fs::write(agents_dir.join("simple.md"), "# Plain agent\n").unwrap();

        let found = list_agents(Provider::Claude, Some(temp.path()));
        assert!(found.agents.iter().any(|a| a.name == "code-reviewer"
            && a.description == "Reviews pull requests"
            && a.scope == "project"));
        assert!(
            found
                .agents
                .iter()
                .any(|a| a.name == "simple" && a.scope == "project")
        );
        assert!(
            list_agents(Provider::Codex, Some(temp.path()))
                .agents
                .is_empty()
        );
    }
}
