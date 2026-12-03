//! Filesystem watching: notify (FSEvents) on the watch dir plus the optional
//! team dir, non-recursive, funneled through a single trailing 400 ms debounce
//! — any event restarts the timer, and one rescan runs when the burst ends.
//! Mirrors the Windows DispatcherTimer debounce shared by both watchers.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{AppHandle, Manager};

use crate::group_tags::is_under;
use crate::scanner;
use crate::state::path_eq;
use crate::state::{Dirs, Tabs};

const DEBOUNCE: Duration = Duration::from_millis(400);

/// Outside files each tagged into a group get a watch on their folder, up to
/// this many files; past it they refresh only with other rescans.
pub const MAX_EXTERNAL_WATCHERS: usize = 50;

pub struct FsWatch {
    watcher: Mutex<RecommendedWatcher>,
    watched: Mutex<Vec<PathBuf>>,
    /// Folders watched for tagged outside files.
    external: Mutex<Vec<PathBuf>>,
}

enum Msg {
    Changed,
    /// Both ends of a rename, where the platform reports them together: the
    /// tags follow the file (or the folder holding tagged files).
    Renamed(PathBuf, PathBuf),
}

pub fn start(app: &AppHandle) {
    let (tx, rx) = channel::<Msg>();
    let Ok(watcher) = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        // Access events would rescan on every read; everything else may mean a
        // file appeared, changed, vanished or was renamed. Nothing here may
        // take a lock: (re)watching from inside a rescan waits on this thread.
        if let Ok(event) = res {
            if let (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), [from, to]) =
                (&event.kind, event.paths.as_slice())
            {
                let _ = tx.send(Msg::Renamed(from.clone(), to.clone()));
            }
            if !matches!(event.kind, EventKind::Access(_)) {
                let _ = tx.send(Msg::Changed);
            }
        }
    }) else {
        return;
    };

    app.manage(FsWatch {
        watcher: Mutex::new(watcher),
        watched: Mutex::new(Vec::new()),
        external: Mutex::new(Vec::new()),
    });
    rewatch(app);

    let handle = app.clone();
    std::thread::spawn(move || {
        let follow = |msg: Msg| {
            if let Msg::Renamed(from, to) = msg {
                let tabs = handle.state::<Tabs>();
                let mut t = tabs.0.lock().unwrap();
                if t.tags.rename(&from.to_string_lossy(), &to.to_string_lossy()) {
                    let _ = t.tags.save();
                }
            }
        };
        loop {
            // Block for the first event of a burst…
            match rx.recv() {
                Ok(m) => follow(m),
                Err(_) => return,
            }
            // …then keep restarting the trailing timer while events keep landing.
            loop {
                match rx.recv_timeout(DEBOUNCE) {
                    Ok(m) => follow(m),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            scanner::rescan(&handle, false);
        }
    });
}

/// Watches the folders of tagged files that no other watch covers, dropping
/// watches no longer needed. Returns the tagged outside files left unwatched
/// (over the cap, or the folder isn't reachable).
pub fn sync_external(app: &AppHandle, paths: &[String], watch: &Path, team: Option<&Path>) -> Vec<String> {
    let mut unwatched = Vec::new();
    let mut wanted: Vec<PathBuf> = Vec::new();
    let mut files = 0usize;
    for p in paths {
        if is_under(p, &watch.to_string_lossy()) {
            continue; // the recursive watch on the watch folder sees it
        }
        let Some(dir) = Path::new(p).parent() else { continue };
        if team.is_some_and(|td| path_eq(&dir.to_string_lossy(), &td.to_string_lossy())) {
            continue;
        }
        if files >= MAX_EXTERNAL_WATCHERS || !dir.is_dir() {
            unwatched.push(p.clone());
            continue;
        }
        files += 1;
        if !wanted.iter().any(|w| path_eq(&w.to_string_lossy(), &dir.to_string_lossy())) {
            wanted.push(dir.to_path_buf());
        }
    }
    let Some(fs_watch) = app.try_state::<FsWatch>() else { return unwatched };
    let mut watcher = fs_watch.watcher.lock().unwrap();
    let mut external = fs_watch.external.lock().unwrap();
    external.retain(|d| {
        let keep = wanted.iter().any(|w| w == d);
        if !keep {
            let _ = watcher.unwatch(d);
        }
        keep
    });
    for d in wanted {
        if !external.contains(&d) && watcher.watch(&d, RecursiveMode::NonRecursive).is_ok() {
            external.push(d);
        }
    }
    unwatched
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
    // Recursive: each subfolder is a group. Deeper levels aren't scanned, but
    // a tagged file can live down there.
    if watcher.watch(&watch, RecursiveMode::Recursive).is_ok() {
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
