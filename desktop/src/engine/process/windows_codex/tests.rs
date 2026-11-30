use super::*;

fn executable(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut bytes = vec![0u8; 256];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&64u32.to_le_bytes());
    bytes[64..68].copy_from_slice(b"PE\0\0");
    let machine = if cfg!(target_arch = "aarch64") {
        0xaa64u16
    } else {
        0x8664u16
    };
    bytes[68..70].copy_from_slice(&machine.to_le_bytes());
    bytes[70..72].copy_from_slice(&1u16.to_le_bytes());
    bytes[104..108].copy_from_slice(&128u32.to_le_bytes());
    bytes[108..112].copy_from_slice(&128u32.to_le_bytes());
    fs::write(path, bytes).unwrap();
}

fn installation(bin: &Path) -> PathBuf {
    for name in ["codex.exe", HOST, RUNNER, SANDBOX_SETUP] {
        executable(&bin.join(name));
    }
    bin.join("codex.exe")
}

fn discovery(root: &Path, path: &[&Path]) -> Discovery {
    Discovery {
        path: std::env::join_paths(path).unwrap(),
        home: root.join("home"),
        local: root.join("local"),
        npm: root.join("roaming/npm"),
        code_home: root.join("home/.codex"),
        desktop_packages: Vec::new(),
    }
}

#[test]
fn auto_discovery_skips_a_loose_cli_and_preserves_valid_path_order() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first");
    let second = root.path().join("second");
    let third = root.path().join("third");
    executable(&first.join("codex.exe"));
    let expected = installation(&second);
    installation(&third);
    let discovery = discovery(root.path(), &[&first, &second, &third]);
    assert_eq!(discovery.select(None, None).unwrap(), expected);
}

#[test]
fn registered_desktop_install_works_without_a_path_entry_or_cache() {
    let root = tempfile::tempdir().unwrap();
    let mut discovery = discovery(root.path(), &[]);
    executable(&discovery.home.join(".local/bin/codex.exe"));
    let package = root
        .path()
        .join("WindowsApps/OpenAI.Codex_26.10.1.0_x64__2p2nqsd0c76g0");
    let expected = installation(&package.join("app/resources"));
    discovery.desktop_packages.push(package);
    assert_eq!(discovery.select(None, None).unwrap(), expected);
}

#[test]
fn saved_alias_and_deleted_desktop_version_are_recovered_without_saving() {
    let root = tempfile::tempdir().unwrap();
    let mut discovery = discovery(root.path(), &[]);
    let alias = discovery.home.join(".local/bin/codex.exe");
    executable(&alias);
    let obsolete = discovery.local.join("OpenAI/Codex/bin/obsolete/codex.exe");
    let old_package = root
        .path()
        .join("WindowsApps/OpenAI.Codex_26.9.0.0_x64__2p2nqsd0c76g0/app/resources/codex.exe");
    let package = root
        .path()
        .join("WindowsApps/OpenAI.Codex_26.10.1.0_x64__2p2nqsd0c76g0");
    let expected = installation(&package.join("app/resources"));
    discovery.desktop_packages.push(package);
    for saved in [&alias, &obsolete, &old_package] {
        assert_eq!(discovery.select(Some(saved), None).unwrap(), expected);
    }
    assert!(!obsolete.exists());
    assert!(!old_package.exists());
}

#[test]
fn custom_path_and_environment_override_are_not_silently_replaced() {
    let root = tempfile::tempdir().unwrap();
    let good = installation(&root.path().join("good"));
    let broken = root.path().join("custom/codex.exe");
    executable(&broken);
    let discovery = discovery(root.path(), &[good.parent().unwrap()]);
    assert!(
        discovery
            .select(Some(&broken), None)
            .unwrap_err()
            .contains("安装不完整")
    );
    assert!(discovery.select(None, Some(&broken)).is_err());
    assert_eq!(discovery.select(Some(&good), Some(&broken)).unwrap(), good);
    assert!(
        discovery
            .select(Some(Path::new("codex.exe")), None)
            .is_err()
    );
}

#[test]
fn hard_link_alias_resolves_only_to_its_complete_installation() {
    let root = tempfile::tempdir().unwrap();
    let discovery = discovery(root.path(), &[]);
    let original = installation(&discovery.local.join("OpenAI/Codex/bin/original"));
    let alias = discovery.home.join(".local/bin/codex.exe");
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    fs::hard_link(&original, &alias).unwrap();
    installation(&discovery.local.join("OpenAI/Codex/bin/different"));
    assert_eq!(
        discovery.resolve(&alias, &discovery.candidates()).unwrap(),
        original
    );
}

#[test]
fn resources_layout_accepts_matching_helpers_and_rejects_missing_components() {
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("package");
    let cli = package.join("bin/codex.exe");
    executable(&cli);
    fs::write(
        package.join("codex-package.json"),
        br#"{"layoutVersion":1}"#,
    )
    .unwrap();
    for name in [HOST, RUNNER, SANDBOX_SETUP] {
        executable(&package.join("codex-resources").join(name));
    }
    assert!(complete_native(&cli));
    fs::remove_file(package.join("codex-resources").join(HOST)).unwrap();
    executable(&package.join("bin").join(HOST));
    assert!(complete_native(&cli));
    fs::remove_file(package.join("codex-resources").join(RUNNER)).unwrap();
    assert!(!complete_native(&cli));
}

#[test]
fn truncated_executable_is_not_an_available_installation() {
    let root = tempfile::tempdir().unwrap();
    let first = installation(&root.path().join("partial"));
    let second = installation(&root.path().join("complete"));
    fs::OpenOptions::new()
        .write(true)
        .open(&first)
        .unwrap()
        .set_len(180)
        .unwrap();
    let discovery = discovery(
        root.path(),
        &[first.parent().unwrap(), second.parent().unwrap()],
    );
    assert!(!pe_executable(&first));
    assert_eq!(discovery.select(None, None).unwrap(), second);
    fs::write(second.with_file_name(HOST), b"MZpartial").unwrap();
    assert!(discovery.select(None, None).is_err());
}

fn npm_package(root: &Path, nested: bool) -> PathBuf {
    let package = root.join("node_modules/@openai/codex");
    fs::create_dir_all(package.join("bin")).unwrap();
    fs::write(package.join("package.json"), br#"{"name":"@openai/codex"}"#).unwrap();
    fs::write(
        package.join("bin/codex.js"),
        b"// official npm entrypoint fixture",
    )
    .unwrap();
    #[cfg(target_arch = "aarch64")]
    let suffix = "node_modules/@openai/codex-win32-arm64";
    #[cfg(not(target_arch = "aarch64"))]
    let suffix = "node_modules/@openai/codex-win32-x64";
    let platform = if nested {
        package.join(suffix)
    } else {
        root.join(suffix)
    };
    fs::create_dir_all(&platform).unwrap();
    fs::write(platform.join("package.json"), b"{}").unwrap();
    #[cfg(target_arch = "aarch64")]
    let target = "aarch64-pc-windows-msvc";
    #[cfg(not(target_arch = "aarch64"))]
    let target = "x86_64-pc-windows-msvc";
    installation(&platform.join("vendor").join(target).join("bin"));
    package.join("bin/codex.js")
}

#[test]
fn npm_nested_and_hoisted_dependencies_keep_the_js_launcher() {
    for nested in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let npm = root.path().join("npm");
        let script = npm_package(&npm, nested);
        executable(&npm.join("node.exe"));
        let shim = npm.join("codex.cmd");
        fs::write(&shim, b"fixture shim").unwrap();
        let discovery = discovery(root.path(), &[&npm]);
        assert_eq!(discovery.resolve(&shim, &[]).unwrap(), shim);
        assert_eq!(discovery.resolve(&script, &[]).unwrap(), script);
        let command =
            configured_cli_command(Provider::Codex, &shim, discovery.path.clone()).unwrap();
        assert_eq!(command.get_program(), npm.join("node.exe"));
        assert_eq!(Path::new(command.get_args().next().unwrap()), script);
        for (key, value) in command.get_envs() {
            if key == "PATH" {
                assert!(value.is_some());
            }
        }
    }
}

#[test]
fn broken_npm_platform_package_falls_back_to_desktop() {
    let root = tempfile::tempdir().unwrap();
    let mut discovery = discovery(root.path(), &[]);
    let script = npm_package(&discovery.npm, true);
    executable(&discovery.npm.join("node.exe"));
    // Missing platform metadata makes the official launcher ignore that directory.
    let package = script.parent().unwrap().parent().unwrap();
    let platform_root = package.join("node_modules/@openai");
    for entry in fs::read_dir(platform_root).unwrap() {
        fs::remove_file(entry.unwrap().path().join("package.json")).unwrap();
    }
    assert!(discovery.resolve(&script, &[]).is_err());
    let desktop = root.path().join("desktop");
    let expected = installation(&desktop.join("app/resources"));
    discovery.desktop_packages.push(desktop);
    assert_eq!(discovery.select(None, None).unwrap(), expected);
}

#[test]
fn no_helper_from_another_installation_is_ever_copied_or_attached() {
    let root = tempfile::tempdir().unwrap();
    let discovery = discovery(root.path(), &[]);
    let loose = discovery.home.join(".local/bin/codex.exe");
    executable(&loose);
    let unrelated = installation(&discovery.local.join("OpenAI/Codex/bin/complete"));
    assert!(discovery.resolve(&loose, &[unrelated.clone()]).is_err());
    assert_eq!(discovery.select(Some(&loose), None).unwrap(), unrelated);
    assert!(!loose.with_file_name(HOST).exists());
}

#[test]
fn offline_machine_with_no_complete_installation_has_an_actionable_error() {
    let root = tempfile::tempdir().unwrap();
    let discovery = discovery(root.path(), &[]);
    executable(&discovery.home.join(".local/bin/codex.exe"));
    // Private plugin, npx, and npm retirement caches must not become candidates.
    installation(&discovery.code_home.join("plugins/.plugin-appserver"));
    installation(
        &discovery
            .npm
            .join("node_modules/@openai/.codex-retired/bin"),
    );
    assert_eq!(discovery.select(None, None).unwrap_err(), NOT_FOUND);
}

#[test]
fn live_installation_probe() {
    // Opt-in local verification only: CI needs no Codex installation or account.
    let Some(marker) = std::env::var_os("NAROLINK_TEST_LIVE_CODEX") else {
        return;
    };
    assert_eq!(marker, "1");
    let executable = detected_cli_path(Provider::Codex).expect("complete local Codex");
    eprintln!("Naro resolved Codex: {}", executable.display());
    let output = cli_command(Provider::Codex)
        .unwrap()
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{}", String::from_utf8_lossy(&output.stdout));
}
