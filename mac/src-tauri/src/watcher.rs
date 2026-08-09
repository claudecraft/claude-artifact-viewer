//! Filesystem watching: notify (FSEvents) on the watch dir plus the optional
//! team dir, non-recursive, funneled through a single trailing 400 ms debounce
//! — any event restarts the timer, and one rescan runs when the burst ends.
//! Mirrors the Windows DispatcherTimer debounce shared by both watchers.

use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{AppHandle, Manager};

use crate::scanner;
use crate::state::Dirs;

const DEBOUNCE: Duration = Duration::from_millis(400);

pub struct FsWatch {
    watcher: Mutex<RecommendedWatcher>,
    watched: Mutex<Vec<PathBuf>>,
}

pub fn start(app: &AppHandle) {
    let (tx, rx) = channel::<()>();
    let Ok(watcher) = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        // Access events would rescan on every read; everything else may mean a
        // file appeared, changed, vanished or was renamed.
        if let Ok(event) = res {
            if !matches!(event.kind, EventKind::Access(_)) {
                let _ = tx.send(());
            }
        }
    }) else {
        return;
    };

    app.manage(FsWatch {
        watcher: Mutex::new(watcher),
        watched: Mutex::new(Vec::new()),
    });
    rewatch(app);

    let handle = app.clone();
    std::thread::spawn(move || loop {
        // Block for the first event of a burst…
        if rx.recv().is_err() {
            return;
        }
        // …then keep restarting the trailing timer while events keep landing.
        loop {
            match rx.recv_timeout(DEBOUNCE) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        scanner::rescan(&handle, false);
    });
}

/// Re-points the watcher at the current watch/team dirs. Called at startup and
/// whenever either folder changes, so folder remaps take effect live.
pub fn rewatch(app: &AppHandle) {
    let dirs = app.state::<Dirs>();
    let watch = dirs.watch.read().unwrap().clone();
    let team = dirs.team.read().unwrap().clone();

    let fs_watch = app.state::<FsWatch>();
    let mut watcher = fs_watch.watcher.lock().unwrap();
    let mut watched = fs_watch.watched.lock().unwrap();
    for p in watched.drain(..) {
        let _ = watcher.unwatch(&p);
    }
    if watcher.watch(&watch, RecursiveMode::NonRecursive).is_ok() {
        watched.push(watch);
    }
    // A separate watch rather than a recursive one: a shared folder is somebody
    // else's disk as far as reliability goes — losing it must not take the main
    // watch with it.
    if let Some(team) = team {
        if watcher.watch(&team, RecursiveMode::NonRecursive).is_ok() {
            watched.push(team);
        }
    }
}
