use super::*;

const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

#[test]
fn finder_path_includes_user_and_node_install_directories() {
    let home = Path::new("/Users/naro test");
    let path = macos_cli_search_path(OsStr::new(SYSTEM_PATH), Some(home)).unwrap();
    let directories: Vec<_> = std::env::split_paths(&path).collect();
    assert_eq!(
        directories,
        [
            "/usr/bin",
            "/bin",
            "/usr/sbin",
            "/sbin",
            "/Users/naro test/.local/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ]
        .map(PathBuf::from)
    );
}

#[test]
fn explicit_path_order_is_preserved_without_duplicate_fallbacks() {
    let inherited = OsStr::new("/custom node/bin:/usr/local/bin:/opt/homebrew/bin:/usr/bin");
    let path = macos_cli_search_path(inherited, None).unwrap();
    let directories: Vec<_> = std::env::split_paths(&path).collect();
    assert_eq!(
        directories,
        [
            "/custom node/bin",
            "/usr/local/bin",
            "/opt/homebrew/bin",
            "/usr/bin",
            "/bin",
            "/usr/sbin",
            "/sbin",
        ]
        .map(PathBuf::from)
    );
}

#[test]
fn missing_path_does_not_add_the_current_directory() {
    let path = macos_cli_search_path(OsStr::new(""), None).unwrap();
    let directories: Vec<_> = std::env::split_paths(&path).collect();
    assert!(!directories.is_empty());
    assert!(directories.iter().all(|directory| directory.is_absolute()));
    assert!(directories.contains(&PathBuf::from("/usr/local/bin")));
    assert!(directories.contains(&PathBuf::from("/opt/homebrew/bin")));
}

struct TestDirectory(PathBuf);

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn npm_codex_and_explicit_js_start_with_a_system_only_parent_path() {
    const PROBE: &str = "NAROLINK_TEST_CLI_PATH_PROBE";
    if std::env::var_os(PROBE).is_some() {
        let mut command = cli_command(Provider::Codex).unwrap();
        let output = command.arg("--version").output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"fixture-node-runtime\n");
        // Resolving a CLI must not change the application's global environment.
        assert_eq!(std::env::var("PATH").unwrap(), SYSTEM_PATH);
        return;
    }

    use std::os::unix::fs::{PermissionsExt, symlink};
    let directory =
        TestDirectory(std::env::temp_dir().join(format!("naro-cli-path-{}", uuid::Uuid::new_v4())));
    let bin = directory.0.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let node = bin.join("node");
    std::fs::write(&node, b"#!/bin/sh\nprintf 'fixture-node-runtime\\n'\n").unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    let script = directory.0.join("codex.mjs");
    std::fs::write(&script, b"#!/usr/bin/env node\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&script, bin.join("codex")).unwrap();

    // Isolate HOME/PATH in a child test process; do not mutate global env while
    // other tests run. Cover both an npm-style symlink and an explicit JS CLI.
    for explicit in [false, true] {
        let mut probe = Command::new(std::env::current_exe().unwrap());
        probe
            .args([
                "--exact",
                "engine::process::tests::npm_codex_and_explicit_js_start_with_a_system_only_parent_path",
                "--nocapture",
            ])
            .env(PROBE, "1")
            .env("HOME", &directory.0)
            .env("NAROLINK_STATE_DIR", directory.0.join("state"))
            .env("PATH", SYSTEM_PATH)
            .env_remove("NAROLINK_CODEX_CLI");
        if explicit {
            probe.env("NAROLINK_CODEX_CLI", &script);
        }
        let output = probe.output().unwrap();
        assert!(
            output.status.success(),
            "explicit={explicit}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn detected_cli_path_uses_the_first_match_and_preserves_the_launcher() {
    const PROBE: &str = "NAROLINK_TEST_DETECTED_CLI_PATH";
    if let Some(directory) = std::env::var_os(PROBE).map(PathBuf::from) {
        let expected = directory.join(std::env::var("NAROLINK_TEST_EXPECTED_CLI").unwrap());
        let detected = detected_cli_path(Provider::Codex).unwrap();
        assert_eq!(detected, expected);
        let mut paths = crate::settings::CliPaths::default();
        crate::settings::fill_detected_cli_paths(&mut paths);
        assert_eq!(paths[&Provider::Codex], expected.to_str().unwrap());
        assert!(crate::settings::save_cli_paths(&mut paths).is_ok());
        let output = cli_command(Provider::Codex).unwrap().output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"detected-cli\n");
        return;
    }

    use std::os::unix::fs::{PermissionsExt, symlink};
    let directory = tempfile::tempdir().unwrap();
    for name in ["first bin", "second bin", ".local/bin"] {
        let bin = directory.path().join(name);
        std::fs::create_dir_all(&bin).unwrap();
        let node = bin.join("node");
        std::fs::write(&node, b"#!/bin/sh\nprintf 'detected-cli\\n'\n").unwrap();
        std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = bin.join("codex.mjs");
        std::fs::write(&script, b"#!/usr/bin/env node\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&script, bin.join("codex")).unwrap();
    }

    for (explicit, search_dirs, expected) in [
        (None, vec!["first bin", "second bin"], "first bin/codex"),
        (None, vec!["second bin", "first bin"], "second bin/codex"),
        (None, vec![], ".local/bin/codex"),
        (
            Some("second bin/codex.mjs"),
            vec!["first bin", "second bin"],
            "second bin/codex.mjs",
        ),
    ] {
        let path = std::env::join_paths(
            search_dirs
                .into_iter()
                .map(|name| directory.path().join(name)),
        )
        .unwrap();
        let state = tempfile::tempdir().unwrap();
        let mut probe = Command::new(std::env::current_exe().unwrap());
        probe
            .args([
                "--exact",
                "engine::process::tests::detected_cli_path_uses_the_first_match_and_preserves_the_launcher",
                "--nocapture",
            ])
            .env(PROBE, directory.path())
            .env("NAROLINK_TEST_EXPECTED_CLI", expected)
            .env("HOME", directory.path())
            .env("PATH", &path)
            .env("NAROLINK_STATE_DIR", state.path())
            .env_remove("NAROLINK_CODEX_CLI")
            .env("NAROLINK_CLAUDE_CLI", directory.path().join("missing-claude"))
            .env("NAROLINK_AGY_CLI", directory.path().join("missing-agy"));
        if let Some(explicit) = explicit {
            probe.env("NAROLINK_CODEX_CLI", directory.path().join(explicit));
        }
        let output = probe.output().unwrap();
        assert!(
            output.status.success(),
            "expected={expected}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn detected_cli_path_rejects_missing_and_non_executable_files() {
    const PROBE: &str = "NAROLINK_TEST_INVALID_DETECTED_CLI_PATH";
    if std::env::var_os(PROBE).is_some() {
        assert!(detected_cli_path(Provider::Codex).is_none());
        return;
    }

    let directory = tempfile::tempdir().unwrap();
    let invalid = directory.path().join("not-executable");
    std::fs::write(&invalid, b"fixture").unwrap();
    for executable in [invalid, directory.path().join("missing")] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "engine::process::tests::detected_cli_path_rejects_missing_and_non_executable_files",
                "--nocapture",
            ])
            .env(PROBE, "1")
            .env("NAROLINK_CODEX_CLI", &executable)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn saved_cli_path_overrides_the_environment_and_can_be_cleared() {
    use crate::settings::{CliPaths, cli_paths, save_cli_paths};
    use std::os::unix::fs::PermissionsExt;

    const PROBE: &str = "NAROLINK_TEST_SAVED_CLI_PATH";
    if let Some(directory) = std::env::var_os(PROBE).map(PathBuf::from) {
        let script = directory.join("custom cli/codex.mjs");
        let mut paths = CliPaths::from([(Provider::Codex, format!("\"{}\"", script.display()))]);
        assert!(save_cli_paths(&mut paths).is_ok());
        assert_eq!(paths[&Provider::Codex], script.to_str().unwrap());
        assert_eq!(cli_paths().unwrap(), paths);
        let output = cli_command(Provider::Codex).unwrap().output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"configured-cli\n");

        paths.insert(Provider::Codex, "codex".into());
        let error = save_cli_paths(&mut paths).err().unwrap();
        assert_eq!(error.provider, Some(Provider::Codex));
        assert_eq!(
            cli_paths().unwrap()[&Provider::Codex],
            script.to_str().unwrap()
        );

        paths.clear();
        assert!(save_cli_paths(&mut paths).is_ok());
        let fallback = cli_command(Provider::Codex).unwrap();
        assert_eq!(
            fallback.get_program(),
            directory.join("fallback-codex").as_os_str()
        );
        return;
    }

    let directory = tempfile::tempdir().unwrap();
    let bin = directory.path().join("custom cli");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("codex.mjs"), b"fixture").unwrap();
    let node = bin.join("node");
    std::fs::write(&node, b"#!/bin/sh\nprintf 'configured-cli\\n'\n").unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "engine::process::tests::saved_cli_path_overrides_the_environment_and_can_be_cleared",
            "--nocapture",
        ])
        .env(PROBE, directory.path())
        .env("PATH", SYSTEM_PATH)
        .env("NAROLINK_STATE_DIR", directory.path().join("state"))
        .env(
            "NAROLINK_CODEX_CLI",
            directory.path().join("fallback-codex"),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
