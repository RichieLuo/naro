use super::{RunRevision, store::DB_ERROR};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};
use tokio::sync::watch;

const INTERVAL: Duration = Duration::from_secs(1);

fn lock_path(directory: &Path, run_id: &str) -> PathBuf {
    directory.join("run-checkpoints").join(run_id)
}

/// Other Naro instances can open the same store while this run is still active.
pub(super) struct Lease {
    path: PathBuf,
    file: File,
}

impl Lease {
    pub(super) fn new(directory: &Path, run_id: &str) -> Result<Self, String> {
        let path = lock_path(directory, run_id);
        fs::create_dir_all(directory.join("run-checkpoints")).map_err(|_| DB_ERROR)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| DB_ERROR)?;
        file.try_lock().map_err(|_| DB_ERROR)?;
        Ok(Self { path, file })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.file.unlock();
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) fn owner_gone(directory: &Path, run_id: &str) -> bool {
    if !uuid::Uuid::parse_str(run_id).is_ok_and(|id| id.to_string() == run_id) {
        return false;
    }
    let path = lock_path(directory, run_id);
    match OpenOptions::new().read(true).write(true).open(&path) {
        Ok(file) => {
            if file.try_lock().is_err() {
                return false;
            }
            drop(file);
            let _ = fs::remove_file(path);
            true
        }
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

pub(super) fn during_turn<T>(
    mut revision: watch::Receiver<RunRevision>,
    save: &(impl Fn() -> Result<(), String> + Sync),
    execute: impl FnOnce() -> T,
) -> T {
    // Join the saver before the caller commits the final turns and discards the checkpoints.
    thread::scope(|scope| {
        let (finish, waiting) = mpsc::channel::<()>();
        let worker = thread::Builder::new()
            .name("naro-turn-checkpoint".into())
            .spawn_scoped(scope, move || {
                revision.mark_changed();
                while waiting.recv_timeout(INTERVAL) == Err(RecvTimeoutError::Timeout) {
                    if revision.has_changed().unwrap_or(false) {
                        revision.borrow_and_update();
                        if let Err(error) = save() {
                            eprintln!("Naro: {error}");
                            revision.mark_changed();
                        }
                    }
                }
            });
        if let Err(error) = worker {
            eprintln!("Naro: {error}");
        }
        let result = execute();
        drop(finish);
        result
    })
}
