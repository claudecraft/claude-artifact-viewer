//! Tagged group membership, kept in `.groups.json` in the watch folder: a port
//! of GroupTags.cs, and the same file format, so one watch folder means the
//! same thing to the Windows and Mac builds.
//!
//! A folder group needs nothing stored: the file's location says it. A tag is
//! the other way into a group, for a file that can't or shouldn't move — one a
//! note links to by full path, one in a second group, or one outside the watch
//! folder altogether. The file stays put and the tag records the membership.
//!
//! Keys are paths relative to the watch folder with forward slashes for files
//! inside it (so the folder can move without breaking every key), and absolute
//! paths for anything else. The file is small, hand-editable, and re-read
//! whenever its text changes, so Claude can edit it directly too.

use std::path::{Component, Path, PathBuf};

pub const FILE_NAME: &str = ".groups.json";

#[derive(Default)]
pub struct GroupTags {
    /// key → groups, in the order they were added. Keys compare case-insensitively.
    tags: Vec<(String, Vec<String>)>,
    watch_dir: PathBuf,
    /// The file's text as of the last read or write: equal means nothing
    /// changed, which is also how the viewer's own writes are skipped.
    last_text: Option<Option<String>>,
    /// Why the last read failed, while the tags from before stay in use.
    pub load_error: Option<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl GroupTags {
    pub fn new(watch_dir: &Path) -> Self {
        Self { watch_dir: watch_dir.to_path_buf(), ..Default::default() }
    }

    pub fn file_path(&self) -> PathBuf {
        self.watch_dir.join(FILE_NAME)
    }

    /// Every tagged file, as a full path.
    pub fn paths(&self) -> Vec<String> {
        self.tags.iter().map(|(k, _)| self.path_for(k)).collect()
    }

    /// Every group named by a tag, duplicates included.
    pub fn groups(&self) -> impl Iterator<Item = &String> {
        self.tags.iter().flat_map(|(_, g)| g.iter())
    }

    /// The watch folder changed: its own .groups.json applies from now on.
    pub fn rebase(&mut self, watch_dir: &Path) {
        *self = Self::new(watch_dir);
    }

    /// Re-reads the file if its text differs from the last read or write. True
    /// when the tags changed. A file that doesn't parse (half-written by hand)
    /// keeps the previous tags in force and says why in `load_error`.
    pub fn reload_if_changed(&mut self) -> bool {
        let path = self.file_path();
        let text = if path.is_file() {
            match std::fs::read_to_string(&path) {
                Ok(t) => Some(t),
                Err(_) => return false, // locked mid-write: its own change event brings us back
            }
        } else {
            None
        };
        if self.last_text.as_ref() == Some(&text) {
            return false;
        }
        self.last_text = Some(text.clone());
        let Some(text) = text else {
            self.load_error = None;
            let had = !self.tags.is_empty();
            self.tags.clear();
            return had;
        };
        match self.parse(&text) {
            Ok(parsed) => {
                self.load_error = None;
                self.tags = parsed;
                true
            }
            Err(e) => {
                self.load_error =
                    Some(format!("{FILE_NAME} couldn't be read ({e}); the tags from before are still in use"));
                false
            }
        }
    }

    fn parse(&self, text: &str) -> Result<Vec<(String, Vec<String>)>, String> {
        let mut result: Vec<(String, Vec<String>)> = Vec::new();
        if text.trim().is_empty() {
            return Ok(result);
        }
        let cleaned = strip_json_comments_and_trailing_commas(text);
        let doc: serde_json::Value = serde_json::from_str(&cleaned).map_err(|e| e.to_string())?;
        let obj = doc.as_object().ok_or("expected an object at the top level")?;
        let tags = match obj.get("tags") {
            None | Some(serde_json::Value::Null) => return Ok(result),
            Some(serde_json::Value::Object(m)) => m,
            Some(_) => return Err("\"tags\" should be an object of path → [groups]".to_string()),
        };
        for (raw_key, value) in tags {
            let Some(key) = self.normalize(raw_key) else { continue };
            let groups: Vec<String> = match value {
                serde_json::Value::Array(a) => {
                    a.iter().filter_map(|v| v.as_str()).map(|s| s.trim().to_string()).collect()
                }
                serde_json::Value::String(s) => vec![s.trim().to_string()],
                _ => Vec::new(),
            };
            let slot = match result.iter().position(|(k, _)| same(k, &key)) {
                Some(i) => i,
                None => {
                    result.push((key, Vec::new()));
                    result.len() - 1
                }
            };
            for g in groups {
                if !g.is_empty() && !result[slot].1.iter().any(|x| same(x, &g)) {
                    result[slot].1.push(g);
                }
            }
        }
        result.retain(|(_, g)| !g.is_empty());
        Ok(result)
    }

    /// Writes the file atomically (temp file, then rename), so a reader never
    /// sees half of it. Same shape as Windows: `{ "version": 1, "tags": {…} }`,
    /// keys sorted.
    pub fn save(&mut self) -> std::io::Result<()> {
        let mut ordered: Vec<&(String, Vec<String>)> = self.tags.iter().collect();
        ordered.sort_by_key(|(k, _)| k.to_lowercase());
        let mut map = serde_json::Map::new();
        for (k, g) in ordered {
            map.insert(k.clone(), serde_json::Value::from(g.clone()));
        }
        let doc = serde_json::json!({ "version": 1, "tags": serde_json::Value::Object(map) });
        let text = serde_json::to_string_pretty(&doc).unwrap_or_default();
        let path = self.file_path();
        let tmp = PathBuf::from(format!("{}.tmp", path.display()));
        std::fs::write(&tmp, &text)?;
        std::fs::rename(&tmp, &path)?;
        self.last_text = Some(Some(text));
        self.load_error = None;
        Ok(())
    }

    pub fn tags_of(&self, path: &str) -> Vec<String> {
        let key = self.key_for(path);
        self.tags
            .iter()
            .find(|(k, _)| same(k, &key))
            .map(|(_, g)| g.clone())
            .unwrap_or_default()
    }

    /// Replaces a file's tags. True when that changed anything.
    pub fn set(&mut self, path: &str, groups: &[String]) -> bool {
        let key = self.key_for(path);
        let mut list: Vec<String> = Vec::new();
        for g in groups {
            if !list.iter().any(|x| same(x, g)) {
                list.push(g.clone());
            }
        }
        let at = self.tags.iter().position(|(k, _)| same(k, &key));
        let current = at.map(|i| self.tags[i].1.clone()).unwrap_or_default();
        if current == list {
            return false;
        }
        match (at, list.is_empty()) {
            (Some(i), true) => {
                self.tags.remove(i);
            }
            (Some(i), false) => self.tags[i].1 = list,
            (None, false) => self.tags.push((key, list)),
            (None, true) => {}
        }
        true
    }

    pub fn add(&mut self, path: &str, group: &str) -> bool {
        let mut current = self.tags_of(path);
        if current.iter().any(|g| same(g, group)) {
            return false;
        }
        current.push(group.to_string());
        self.set(path, &current)
    }

    pub fn remove(&mut self, path: &str, group: &str) -> bool {
        let current = self.tags_of(path);
        if !current.iter().any(|g| same(g, group)) {
            return false;
        }
        let kept: Vec<String> = current.into_iter().filter(|g| !same(g, group)).collect();
        self.set(path, &kept)
    }

    /// Follows a rename: a tagged file, or a folder holding tagged files. Two
    /// keys landing on one path merge their groups.
    pub fn rename(&mut self, old_path: &str, new_path: &str) -> bool {
        let mut changed = false;
        let old_trim = old_path.trim_end_matches(['/', '\\']);
        for key in self.tags.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>() {
            let full = self.path_for(&key);
            let moved = if same(&full, old_path) {
                Some(new_path.to_string())
            } else if is_under(&full, old_path) {
                Some(
                    Path::new(new_path)
                        .join(&full[old_trim.len() + 1..])
                        .to_string_lossy()
                        .into_owned(),
                )
            } else {
                None
            };
            let Some(moved) = moved else { continue };
            let i = self.tags.iter().position(|(k, _)| same(k, &key)).unwrap();
            let (_, groups) = self.tags.remove(i);
            let new_key = self.key_for(&moved);
            match self.tags.iter().position(|(k, _)| same(k, &new_key)) {
                Some(j) => {
                    for g in groups {
                        if !self.tags[j].1.iter().any(|x| same(x, &g)) {
                            self.tags[j].1.push(g);
                        }
                    }
                }
                None => self.tags.push((new_key, groups)),
            }
            changed = true;
        }
        changed
    }

    /// Drops the tags of files inside the watch folder that are no longer
    /// there. Files outside it stay listed, greyed: a share being offline is
    /// not the file being gone.
    pub fn prune_missing_inside(&mut self) -> bool {
        if !self.watch_dir.is_dir() {
            return false; // the folder itself is unreachable: not every file deleted
        }
        let before = self.tags.len();
        let watch = self.watch_dir.clone();
        self.tags.retain(|(k, _)| Path::new(k).is_absolute() || watch.join(k).is_file());
        self.tags.len() != before
    }

    /// Relative with forward slashes inside the watch folder; absolute anywhere else.
    pub fn key_for(&self, full_path: &str) -> String {
        let watch = self.watch_dir.to_string_lossy();
        if is_under(full_path, &watch) {
            let rel = &full_path[watch.trim_end_matches(['/', '\\']).len() + 1..];
            rel.replace('\\', "/")
        } else {
            full_path.to_string()
        }
    }

    pub fn path_for(&self, key: &str) -> String {
        if Path::new(key).is_absolute() {
            key.to_string()
        } else {
            let joined = self.watch_dir.join(key.replace('/', std::path::MAIN_SEPARATOR_STR));
            normalize_lexically(&joined).to_string_lossy().into_owned()
        }
    }

    /// A key as written in the file, in the form kept here; None if not a path.
    fn normalize(&self, key: &str) -> Option<String> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return None;
        }
        let full = if Path::new(trimmed).is_absolute() {
            normalize_lexically(Path::new(trimmed))
        } else {
            normalize_lexically(&self.watch_dir.join(trimmed.replace('/', std::path::MAIN_SEPARATOR_STR)))
        };
        Some(self.key_for(&full.to_string_lossy()))
    }
}

/// Case-insensitive "is `path` strictly inside `dir`" on path text.
pub fn is_under(path: &str, dir: &str) -> bool {
    let d = dir.trim_end_matches(['/', '\\']);
    if path.len() <= d.len() + 1 {
        return false;
    }
    let (head, rest) = path.split_at(d.len());
    same(head, d) && rest.starts_with(['/', '\\'])
}

fn normalize_lexically(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// .groups.json is hand-editable, so like the Windows reader (AllowTrailingCommas,
/// CommentHandling.Skip) it accepts // and /* */ comments and trailing commas.
fn strip_json_comments_and_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut in_str) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if c == ',' {
            // Drop it if the next non-space character closes an object or array
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if !matches!(chars.get(j), Some('}') | Some(']')) {
                out.push(c);
            }
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("av-tags-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_the_windows_format_with_comments_and_commas() {
        let d = dir("read");
        let outside = if cfg!(windows) { "C:/notes/plan.md" } else { "/notes/plan.md" };
        std::fs::write(
            d.join(FILE_NAME),
            format!("{{ // hand edited\n \"version\": 1,\n \"tags\": {{ \"a.md\": [\"web\", \"Web\", \"ops\",], \"sub/b.md\": \"web\", \"{outside}\": [\"web\"], \"c.md\": [] }}, }}"),
        )
        .unwrap();
        let mut t = GroupTags::new(&d);
        assert!(t.reload_if_changed());
        assert!(t.load_error.is_none());
        assert_eq!(t.tags_of(&d.join("a.md").to_string_lossy()), vec!["web", "ops"]);
        assert_eq!(t.tags_of(&d.join("sub").join("b.md").to_string_lossy()), vec!["web"]);
        assert_eq!(t.paths().len(), 3, "empty list dropped");
        assert!(!t.reload_if_changed(), "unchanged text is not a change");
    }

    #[test]
    fn bad_json_keeps_previous_tags() {
        let d = dir("bad");
        std::fs::write(d.join(FILE_NAME), r#"{"tags":{"a.md":["x"]}}"#).unwrap();
        let mut t = GroupTags::new(&d);
        t.reload_if_changed();
        std::fs::write(d.join(FILE_NAME), r#"{"tags":{"a.md":["#).unwrap();
        assert!(!t.reload_if_changed());
        assert!(t.load_error.is_some());
        assert_eq!(t.tags_of(&d.join("a.md").to_string_lossy()), vec!["x"]);
    }

    #[test]
    fn set_add_remove_save_round_trip() {
        let d = dir("rt");
        let a = d.join("a.md").to_string_lossy().into_owned();
        let mut t = GroupTags::new(&d);
        assert!(t.add(&a, "web"));
        assert!(!t.add(&a, "WEB"), "case-insensitive");
        assert!(t.add(&a, "ops"));
        assert!(t.remove(&a, "web"));
        t.save().unwrap();
        let text = std::fs::read_to_string(d.join(FILE_NAME)).unwrap();
        assert!(text.contains("\"version\": 1") && text.contains("\"a.md\""), "{text}");
        let mut again = GroupTags::new(&d);
        again.reload_if_changed();
        assert_eq!(again.tags_of(&a), vec!["ops"]);
        assert!(!t.reload_if_changed(), "own write is not a change");
    }

    #[test]
    fn rename_follows_files_and_folders_and_prune_drops_gone() {
        let d = dir("ren");
        let p = |s: &str| d.join(s).to_string_lossy().into_owned();
        let mut t = GroupTags::new(&d);
        t.add(&p("a.md"), "web");
        t.add(&p("old/b.md"), "ops");
        assert!(t.rename(&p("a.md"), &p("z.md")));
        assert!(t.rename(&p("old"), &p("new")));
        assert_eq!(t.tags_of(&p("z.md")), vec!["web"]);
        assert_eq!(t.tags_of(&d.join("new").join("b.md").to_string_lossy()), vec!["ops"]);
        assert!(t.prune_missing_inside(), "neither file exists on disk");
        assert!(t.paths().is_empty());
    }

    #[test]
    fn keys_are_relative_inside_and_absolute_outside() {
        let d = dir("keys");
        let t = GroupTags::new(&d);
        assert_eq!(t.key_for(&d.join("g").join("x.md").to_string_lossy()), "g/x.md");
        let out = std::env::temp_dir().join("elsewhere.md").to_string_lossy().into_owned();
        assert_eq!(t.key_for(&out), out);
        assert!(is_under(&d.join("x").to_string_lossy(), &d.to_string_lossy()));
        assert!(!is_under(&d.to_string_lossy(), &d.to_string_lossy()));
    }
}
