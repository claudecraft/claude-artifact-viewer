use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

use chrono::{DateTime, Local};

use crate::ignore::IgnoreList;

/// The folders the three custom protocols serve from. `watch` and `team` can be
/// remapped at runtime (folder change / team toggle), so they live behind a lock.
pub struct Dirs {
    pub watch: RwLock<PathBuf>,
    pub team: RwLock<Option<PathBuf>>,
    pub render: PathBuf,
    pub lib: PathBuf,
    pub app_data: PathBuf,
    /// Sync litter kept out of every scan (settings `ignore` / `ignoreDefaults`).
    pub ignore: RwLock<IgnoreList>,
    /// Outside folders served on the external scheme, by id (the first path
    /// segment): only folders holding a tagged file that has been shown.
    pub external: RwLock<Vec<(String, PathBuf)>>,
}

impl Dirs {
    pub fn init(app_data: PathBuf, watch: PathBuf, lib_dir: PathBuf) -> std::io::Result<Self> {
        let render = app_data.join("render");
        std::fs::create_dir_all(&render)?;
        std::fs::create_dir_all(&watch)?;

        // Before the first scan, or the litter it exists to hide gets a tab on the way past
        let ignore = RwLock::new(IgnoreList::from_settings(&app_data));
        Ok(Self {
            ignore,
            external: RwLock::new(Vec::new()),
            watch: RwLock::new(watch),
            team: RwLock::new(None),
            render,
            lib: lib_dir,
            app_data,
        })
    }
}

/// Which folder an artifact came from. Origin is an attribute of the file, not
/// of the row it happens to sit in — a pinned team artifact keeps its badge.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Mine,
    Team,
    /// Outside both folders, here only because it was tagged into a group.
    External,
}

#[derive(Clone)]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub last_write: DateTime<Local>,
    pub origin: Origin,
    /// The folder group: the subfolder of the watch folder it lives in; "" for none.
    pub group: String,
    /// Tagged but not at its path: offline, renamed or deleted.
    pub missing: bool,
}

/// Case-insensitive path equality, matching the Windows OrdinalIgnoreCase
/// comparisons (macOS's default filesystem is case-insensitive too).
pub fn path_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// All tab/selection state, mirroring the WPF window's fields. One logical
/// selection across the three rows; closing is non-destructive (`closed` hides
/// a tab until its file is rewritten).
#[derive(Default)]
pub struct TabsState {
    pub scanned: Vec<FileEntry>,
    pub pinned_row: Vec<FileEntry>,
    pub team_row: Vec<FileEntry>,
    pub main_row: Vec<FileEntry>,
    /// path → closedAt; paths compare case-insensitively.
    pub closed: Vec<(String, DateTime<Local>)>,
    /// Ordered so the pinned row keeps the order things were pinned in.
    pub pinned_paths: Vec<String>,
    pub selection: Option<String>,
    pub rendered_path: Option<String>,
    pub rendered_write: Option<DateTime<Local>>,
    pub title: String,
    /// The toolbar's second line: the current doc's timestamp, or a transient
    /// message ("kept → …", errors) that stays until the next render replaces it.
    pub status: String,
    pub always_on_top: bool,
    /// What's in the sidebar's search box (trimmed); empty = no filter.
    pub query: String,
    /// Content hits for `query`, one per file. Empty until the search finishes.
    pub hits: Vec<crate::search::SearchHit>,
    /// A content search for `query` is queued or running.
    pub search_running: bool,
    /// Tagged group membership (.groups.json in the watch folder).
    pub tags: crate::group_tags::GroupTags,
    /// The group the main row shows: groups::ALL, groups::UNGROUPED, or a name.
    pub group: String,
    /// Folder groups as spelled on disk, refreshed each scan.
    pub folder_group_names: Vec<String>,
    /// Newest write seen among your own files: tells "something arrived" from
    /// "a rescan merely ran" — only an arrival may pull the view to another group.
    pub latest_write: Option<DateTime<Local>>,
    /// Tagged outside files that have no watcher of their own (cap, or folder offline).
    pub unwatched_externals: Vec<String>,
}

impl TabsState {
    pub fn is_pinned(&self, path: &str) -> bool {
        self.pinned_paths.iter().any(|p| path_eq(p, path))
    }

    pub fn closed_at(&self, path: &str) -> Option<DateTime<Local>> {
        self.closed
            .iter()
            .find(|(p, _)| path_eq(p, path))
            .map(|(_, at)| *at)
    }

    pub fn closed_remove(&mut self, path: &str) -> bool {
        let before = self.closed.len();
        self.closed.retain(|(p, _)| !path_eq(p, path));
        self.closed.len() != before
    }

    pub fn closed_set(&mut self, path: String, at: DateTime<Local>) {
        self.closed.retain(|(p, _)| !path_eq(p, &path));
        self.closed.push((path, at));
    }

    /// Arrow-key and ◀ ▶ order: pinned row, then the main chronological row.
    /// Team artifacts are deliberately absent.
    pub fn nav_order(&self) -> Vec<FileEntry> {
        self.pinned_row
            .iter()
            .chain(self.main_row.iter())
            .cloned()
            .collect()
    }

    /// Every open tab across all three rows, for "is anything showing at all".
    pub fn all_tabs(&self) -> Vec<FileEntry> {
        self.pinned_row
            .iter()
            .chain(self.main_row.iter())
            .chain(self.team_row.iter())
            .cloned()
            .collect()
    }

    /// The one logically selected artifact, resolved against the open rows —
    /// a selection whose tab was just closed resolves to None.
    pub fn current(&self) -> Option<FileEntry> {
        let sel = self.selection.as_deref()?;
        self.all_tabs().into_iter().find(|f| path_eq(&f.path, sel))
    }
}

pub struct Tabs(pub Mutex<TabsState>);

/// Everything rendered through the code shell (the Windows CodeExtensions
/// array). Split out because the control channel's `copy` verb also treats
/// these as text-copyable.
pub const CODE_EXTENSIONS: &[&str] = &[
    "py", "js", "ts", "jsx", "tsx", "cs", "sql", "yaml", "yml", "toml", "xml", "log", "txt",
    "json", "ps1", "sh", "bat", "cmd", "c", "cpp", "h", "java", "rb", "go", "rs", "php", "css",
    "ini", "cfg", "conf",
];

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "md", "markdown", "ipynb", "html", "htm", "pdf", "svg", "png", "jpg", "jpeg", "gif", "webp",
    "bmp", "ico", "avif", "docx", "xlsx", "csv", "tsv", "mp4", "webm", "mp3", "wav",
];

pub fn is_supported(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let e = e.to_ascii_lowercase();
            SUPPORTED_EXTENSIONS.contains(&e.as_str()) || CODE_EXTENSIONS.contains(&e.as_str())
        })
        .unwrap_or(false)
}
