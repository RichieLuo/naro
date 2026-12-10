use super::*;

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, contents).unwrap();
}

#[test]
fn forwarded_shim_follows_absolute_samples() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("nodejs24");
    let node = root.join("node.exe");
    let script = root.join("node_modules/@deepseek-ai/dsh/lib/bin.js");
    write(&node, "fixture node");
    write(&script, "fixture script");
    let bin = directory.path().join(".local/bin");
    let shim = bin.join("dsh.cmd");
    write(
        &shim,
        &format!(
            "@echo off\r\nset \"PATH={};%PATH%\"\r\n\"{}\" \"{}\" %*\r\n",
            root.display(),
            node.display(),
            script.display()
        ),
    );

    let command = forwarded_shim_command(Provider::DeepSeek, &shim, &bin, OsStr::new("")).unwrap();
    assert_eq!(command.get_program(), node.as_os_str());
    let argument = PathBuf::from(command.get_args().next().unwrap());
    assert_eq!(
        argument.canonicalize().unwrap(),
        script.canonicalize().unwrap()
    );
}

#[test]
fn forwarded_shim_expands_dp0_for_npm_layout() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("portable");
    let node = root.join("node.exe");
    let script = root.join("node_modules/@deepseek-ai/dsh/lib/bin.js");
    write(&node, "fixture node");
    write(&script, "fixture script");
    let shim = root.join("dsh.cmd");
    write(
        &shim,
        "@ECHO off\r\nIF EXIST \"%dp0%\\node.exe\" (SET \"_prog=%dp0%\\node.exe\") ELSE (SET \"_prog=node\")\r\nendLocal & \"%_prog%\" \"%dp0%\\node_modules\\@deepseek-ai\\dsh\\lib\\bin.js\" %*\r\n",
    );

    let command = forwarded_shim_command(Provider::DeepSeek, &shim, &root, OsStr::new("")).unwrap();
    assert_eq!(command.get_program(), node.as_os_str());
    let argument = PathBuf::from(command.get_args().next().unwrap());
    assert_eq!(
        argument.canonicalize().unwrap(),
        script.canonicalize().unwrap()
    );
}

#[test]
fn forwarded_shim_rejects_unknown_layout() {
    let directory = tempfile::tempdir().unwrap();
    let bin = directory.path().join("bin");
    let shim = bin.join("dsh.cmd");
    write(&shim, "@echo off\r\nrem no node runtime or script here\r\n");
    assert!(forwarded_shim_command(Provider::DeepSeek, &shim, &bin, OsStr::new("")).is_none());
}

#[test]
fn muse_cmd_resolves_native_binary_from_version_file() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let shim = dir.join("muse.cmd");
    let exe = dir.join("muse-bin-1.4.28-R10562.1.exe");
    write(&shim, "@echo off\r\n");
    write(&exe, "fixture muse");
    write(&dir.join(".muse-version"), "1.4.28-R10562.1\n");

    let command = command_for_executable(Provider::Muse, shim, OsString::new()).unwrap();
    assert_eq!(command.get_program(), exe.as_os_str());
}
