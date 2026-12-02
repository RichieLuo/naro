use super::*;

fn git(root: &Path, args: &[&str]) -> Vec<u8> {
    let result = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}
fn workspace() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    git(root.path(), &["init", "-q"]);
    root
}
#[test]
fn captures_dirty_working_copy_without_modifying_staged_or_untracked_material() {
    let root = workspace();
    fs::write(root.path().join("file.txt"), "staged\n").unwrap();
    git(root.path(), &["add", "file.txt"]);
    fs::write(root.path().join("file.txt"), "unstaged\n").unwrap();
    fs::write(root.path().join("new.txt"), "user untracked\n").unwrap();
    let index = git(root.path(), &["diff", "--cached", "--binary"]);
    let before = capture(root.path()).unwrap();
    assert_eq!(before.files["file.txt"].text.as_deref(), Some("unstaged\n"));
    assert_eq!(before.staged["file.txt"].text.as_deref(), Some("staged\n"));
    assert!(before.files.contains_key("new.txt"));
    fs::write(root.path().join("file.txt"), "unstaged\nhelper addition\n").unwrap();
    let after = capture(root.path()).unwrap();
    let diff = changes(&before, &after);
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].before.as_deref(), Some("unstaged\n"));
    assert_eq!(before.index_hash, after.index_hash);
    assert_eq!(index, git(root.path(), &["diff", "--cached", "--binary"]));
    assert_eq!(
        fs::read_to_string(root.path().join("new.txt")).unwrap(),
        "user untracked\n"
    );
}
#[test]
fn sensitive_symlink_binary_and_oversized_contents_are_not_exposed() {
    let root = workspace();
    fs::write(root.path().join(".env"), "ACCESS_TOKEN=do-not-store").unwrap();
    fs::write(root.path().join("credentials.txt"), "API_KEY=do-not-store").unwrap();
    fs::write(root.path().join("binary.bin"), [0, 1, 2]).unwrap();
    fs::write(root.path().join("large.txt"), vec![b'x'; 300 * 1024]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", root.path().join("link")).unwrap();
    let snapshot = capture(root.path()).unwrap();
    assert!(snapshot.files[".env"].text.is_none());
    assert!(snapshot.files["binary.bin"].text.is_none());
    assert!(snapshot.files["credentials.txt"].text.is_none());
    assert_eq!(snapshot.files["large.txt"].kind, "oversized");
    #[cfg(unix)]
    assert_eq!(snapshot.files["link"].kind, "symlink");
    assert!(
        !serde_json::to_string(&snapshot)
            .unwrap()
            .contains("do-not-store")
    );
}
#[test]
fn deleted_working_file_keeps_its_actual_staged_contents() {
    let root = workspace();
    fs::write(root.path().join("file.txt"), "staged but working deleted\n").unwrap();
    git(root.path(), &["add", "file.txt"]);
    fs::remove_file(root.path().join("file.txt")).unwrap();
    let snapshot = capture(root.path()).unwrap();
    assert!(!snapshot.files.contains_key("file.txt"));
    assert_eq!(
        snapshot.staged["file.txt"].text.as_deref(),
        Some("staged but working deleted\n")
    );
}
#[test]
fn evidence_snapshot_is_immutable_and_does_not_overwrite_an_existing_id() {
    let root = workspace();
    fs::write(root.path().join("file.txt"), "initial\n").unwrap();
    let snapshot = capture(root.path()).unwrap();
    let storage = tempfile::tempdir().unwrap();
    save(storage.path(), &snapshot).unwrap();
    let path = storage.path().join(format!("{}.json", snapshot.id));
    let initial = fs::read(&path).unwrap();
    assert!(save(storage.path(), &snapshot).is_err());
    assert_eq!(fs::read(path).unwrap(), initial);
}
