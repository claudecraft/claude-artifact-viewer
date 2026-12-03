//! Groups: a port of the Windows "Groups" sections of MainWindow.xaml.cs.
//!
//! A file is in a group if it lives in that group's subfolder of the watch
//! folder, or if it's tagged into it (.groups.json, see group_tags.rs). The main
//! tab row shows one group at a time (or all of them); the pinned row is left
//! alone, and a team artifact moves out of the team row into the main row while
//! its group is the one showing.

use std::path::Path;

use chrono::{DateTime, Local};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::group_tags::{is_under, FILE_NAME};
use crate::ignore::IgnoreList;
use crate::scanner;
use crate::settings;
use crate::state::{is_supported, path_eq, Dirs, FileEntry, Origin, Tabs, TabsState};

/// Not a legal folder name, so it can't collide with one.
pub const ALL: &str = "*";
pub const UNGROUPED: &str = "";

/// Folder names, so case doesn't distinguish groups; a tag naming a folder's
/// group in another case is that same group.
pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn label(group: &str) -> String {
    match group {
        ALL => "All".to_string(),
        UNGROUPED => "Ungrouped".to_string(),
        g => g.to_string(),
    }
}

/// A group name as already spelled, by its folder or an existing tag; else as given.
pub fn canonical(t: &TabsState, name: &str) -> String {
    t.folder_group_names
        .iter()
        .find(|g| same(g, name))
        .or_else(|| t.tags.groups().find(|g| same(g, name)))
        .cloned()
        .unwrap_or_else(|| name.to_string())
}

/// Every group a file is in: its folder group first, then its tags.
pub fn groups_of(t: &TabsState, f: &FileEntry) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    if !f.group.is_empty() {
        groups.push(f.group.clone());
    }
    for tag in t.tags.tags_of(&f.path) {
        if !groups.iter().any(|g| same(g, &tag)) {
            groups.push(canonical(t, &tag));
        }
    }
    groups
}

fn is_member(t: &TabsState, f: &FileEntry, group: &str) -> bool {
    !group.is_empty() && (same(&f.group, group) || t.tags.tags_of(&f.path).iter().any(|g| same(g, group)))
}

fn is_ungrouped(t: &TabsState, f: &FileEntry) -> bool {
    f.group.is_empty() && t.tags.tags_of(&f.path).is_empty()
}

fn is_specific(t: &TabsState) -> bool {
    t.group != ALL && t.group != UNGROUPED
}

/// Whether the main row shows it under the current group. All is your own files
/// plus outside ones tagged in; Ungrouped is your own in no group; a group is
/// everything in it, a team artifact included — which then leaves the team row
/// so it's never on screen twice.
pub fn in_main_row(t: &TabsState, f: &FileEntry) -> bool {
    match f.origin {
        Origin::Team => is_specific(t) && is_member(t, f, &t.group),
        _ if t.group == ALL => true,
        _ if t.group == UNGROUPED => f.origin == Origin::Mine && is_ungrouped(t, f),
        _ => is_member(t, f, &t.group),
    }
}

pub fn in_team_row(t: &TabsState, f: &FileEntry) -> bool {
    f.origin == Origin::Team && !in_main_row(t, f)
}

/// The group to switch to so a file out of view can be shown.
pub fn preferred_group(t: &TabsState, f: &FileEntry) -> String {
    groups_of(t, f).into_iter().next().unwrap_or_default()
}

/// Open, unpinned artifacts of every origin: what the main and team rows draw from.
pub fn main_pool(t: &TabsState) -> Vec<FileEntry> {
    t.scanned
        .iter()
        .filter(|f| t.closed_at(&f.path).is_none() && !t.is_pinned(&f.path))
        .cloned()
        .collect()
}

/// Every group there is, folder and tagged, each once, by name.
pub fn known_groups(t: &TabsState) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for g in t.folder_group_names.iter().chain(t.tags.groups()) {
        if !names.iter().any(|n| same(n, g)) {
            names.push(canonical(t, g));
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    names
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Chip {
    pub key: String,
    pub label: String,
    pub count: usize,
    pub current: bool,
}

/// All, Ungrouped, then each group by name, with open-tab counts. A group with
/// no open tabs gets no chip — a folder of closed files isn't somewhere to go.
pub fn chips(t: &TabsState) -> Vec<Chip> {
    let pool = main_pool(t);
    let chip = |key: &str, count| Chip { key: key.into(), label: label(key), count, current: same(key, &t.group) };
    let mut chips = vec![chip(ALL, pool.iter().filter(|f| f.origin != Origin::Team).count())];
    let loose = pool.iter().filter(|f| f.origin == Origin::Mine && is_ungrouped(t, f)).count();
    if loose > 0 || t.group == UNGROUPED {
        chips.push(chip(UNGROUPED, loose));
    }
    let mut named: Vec<(String, usize)> = Vec::new();
    for g in pool.iter().flat_map(|f| groups_of(t, f)) {
        match named.iter_mut().find(|(n, _)| same(n, &g)) {
            Some(e) => e.1 += 1,
            None => named.push((g, 1)),
        }
    }
    named.sort_by_key(|(n, _)| n.to_lowercase());
    chips.extend(named.into_iter().map(|(n, c)| Chip {
        current: same(&n, &t.group),
        label: n.clone(),
        key: n,
        count: c,
    }));
    chips
}

/// The chip row stays hidden until a real group exists, so a flat folder looks as it always did.
pub fn bar_visible(chips: &[Chip]) -> bool {
    chips.iter().any(|c| c.key != ALL && c.key != UNGROUPED)
}

/// Shared by tags and folders, since a tag and a folder of one name are one
/// group: a legal folder name, no leading/trailing dot, none of the words the
/// commands give a meaning of their own.
pub fn valid_name(group: &str) -> Result<String, String> {
    let g = group.trim();
    if g.is_empty() {
        return Err("a group needs a name".to_string());
    }
    const BAD: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'];
    if g.contains(BAD)
        || g.starts_with('.')
        || g.ends_with('.')
        || g == ALL
        || g.eq_ignore_ascii_case("all")
        || g.eq_ignore_ascii_case("ungrouped")
    {
        return Err(format!("'{g}' can't be used as a group name"));
    }
    Ok(g.to_string())
}

fn is_ungrouped_word(g: &str) -> bool {
    g.trim().eq_ignore_ascii_case("ungrouped")
}

// ---------- scanning ----------

/// The folder group a path would scan into: its folder, if that's a subfolder the scan reads.
pub fn folder_group_of(watch: &Path, ignore: &IgnoreList, path: &str) -> String {
    let Some(dir) = Path::new(path).parent() else { return String::new() };
    let Some(parent) = dir.parent() else { return String::new() };
    if !path_eq(&parent.to_string_lossy(), watch.to_string_lossy().trim_end_matches(['/', '\\'])) {
        return String::new();
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.starts_with('.') || ignore.ignores(&name) {
        return String::new();
    }
    name
}

pub fn origin_of(watch: &Path, team: Option<&Path>, path: &str) -> Origin {
    if is_under(path, &watch.to_string_lossy()) {
        Origin::Mine
    } else if team.is_some_and(|d| is_under(path, &d.to_string_lossy())) {
        Origin::Team
    } else {
        Origin::External
    }
}

/// An entry for a tagged file the folder scans didn't produce. None for one the
/// viewer can't render, or one inside the watch folder that's gone (its tags
/// are pruned); a missing file anywhere else comes back greyed.
pub fn tagged_entry(watch: &Path, team: Option<&Path>, ignore: &IgnoreList, path: &str) -> Option<FileEntry> {
    let p = Path::new(path);
    if !is_supported(p) {
        return None;
    }
    let origin = origin_of(watch, team, path);
    let group = if origin == Origin::Mine { folder_group_of(watch, ignore, path) } else { String::new() };
    let name = p.file_name()?.to_string_lossy().into_owned();
    if let Ok(meta) = std::fs::metadata(p) {
        if meta.is_file() {
            let last_write: DateTime<Local> = meta.modified().ok()?.into();
            return Some(FileEntry { path: path.to_string(), name, last_write, origin, group, missing: false });
        }
    }
    (origin != Origin::Mine).then(|| FileEntry {
        path: path.to_string(),
        name,
        last_write: DateTime::<Local>::MIN_UTC.into(),
        origin,
        group,
        missing: true,
    })
}

// ---------- describing ----------

/// A command's answer: the file, every group it's now in, and anything worth knowing.
pub fn describe(t: &TabsState, entry: &FileEntry) -> String {
    let groups = groups_of(t, entry);
    let place = if groups.is_empty() {
        "in no group".to_string()
    } else {
        format!(
            "in {}",
            groups
                .iter()
                .map(|g| if same(g, &entry.group) { format!("{g} (folder)") } else { g.clone() })
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let mut notes: Vec<String> = Vec::new();
    if let Some(err) = &t.tags.load_error {
        notes.push(err.clone());
    }
    if entry.origin == Origin::External && groups.is_empty() {
        notes.push("it's outside your folders, so it has left the viewer".to_string());
    }
    if entry.missing || (entry.origin != Origin::Mine && !Path::new(&entry.path).is_file()) {
        notes.push("missing: nothing is at that path".to_string());
    } else if t.unwatched_externals.iter().any(|p| path_eq(p, &entry.path)) {
        notes.push(format!(
            "not watched for changes: {} outside files already are, or its folder isn't reachable, so it refreshes only with other rescans",
            crate::watcher::MAX_EXTERNAL_WATCHERS
        ));
    }
    let tail = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) };
    format!("{} — {place}{tail}", entry.path)
}

// ---------- switching ----------

/// Points the main row at a group and remembers it; selection is the caller's business.
pub fn set_group(app: &AppHandle, t: &mut TabsState, group: &str) {
    if t.group != group {
        let app_data = app.state::<Dirs>().app_data.clone();
        settings::save_setting(&app_data, "group", group);
    }
    t.group = group.to_string();
    scanner::rebuild_rows(t);
}

/// Switches group as the user does: lands on its newest tab unless what's
/// showing is still in view.
pub fn show_group(app: &AppHandle, key: &str) {
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    set_group(app, &mut t, key);
    if t.current().is_none() {
        if let Some(last) = t.main_row.last().map(|f| f.path.clone()) {
            scanner::select_entry(app, &mut t, &last);
        }
    }
    scanner::emit_state(app, &t);
}

// ---------- control verbs ----------

/// Finds the artifact a command names: a full path, "group/file" relative to
/// the watch folder, or a bare filename — the watch folder itself first, then
/// the newest of your own by that name in any group, then anything (team).
pub fn resolve_artifact(t: &TabsState, watch: &Path, arg: &str) -> Result<FileEntry, String> {
    let by_path = |p: &str| t.scanned.iter().find(|f| path_eq(&f.path, p)).cloned();
    let rel = watch.join(arg.replace('/', std::path::MAIN_SEPARATOR_STR));
    let mut entry = by_path(&crate::control::full_path(&rel.to_string_lossy()));
    if entry.is_none() && (arg.contains('/') || arg.contains('\\')) {
        entry = by_path(&crate::control::full_path(arg));
    }
    let named = |f: &&FileEntry| f.name.eq_ignore_ascii_case(arg);
    entry
        .or_else(|| t.scanned.iter().filter(named).filter(|f| f.origin == Origin::Mine).last().cloned())
        .or_else(|| t.scanned.iter().find(named).cloned())
        .ok_or_else(|| format!("no artifact named '{arg}' in {}", watch.display()))
}

/// Like resolve_artifact, plus any renderable file given by path — anywhere on
/// disk, since tagging is how an outside file gets in.
fn resolve_for_tagging(t: &TabsState, dirs: &Dirs, arg: &str) -> Result<FileEntry, String> {
    let watch = dirs.watch.read().unwrap().clone();
    match resolve_artifact(t, &watch, arg) {
        Ok(e) => Ok(e),
        Err(e) if !(arg.contains('/') || arg.contains('\\') || Path::new(arg).is_absolute()) => Err(e),
        Err(_) => {
            let full = if Path::new(arg).is_absolute() {
                crate::control::full_path(arg)
            } else {
                crate::control::full_path(&watch.join(arg).to_string_lossy())
            };
            if !Path::new(&full).is_file() {
                return Err(format!("no file at {full}"));
            }
            if !is_supported(Path::new(&full)) {
                let ext = Path::new(&full).extension().map(|e| e.to_string_lossy().into_owned());
                return Err(match ext {
                    Some(e) => format!("the viewer can't render .{e} files: {full}"),
                    None => format!("the viewer can't render files without an extension: {full}"),
                });
            }
            let team = dirs.team.read().unwrap().clone();
            let ignore = dirs.ignore.read().unwrap().clone();
            tagged_entry(&watch, team.as_deref(), &ignore, &full).ok_or_else(|| format!("no file at {full}"))
        }
    }
}

/// Splits "[file] | group" on the last bar; no file means the one on screen.
fn parse_file_and_group(app: &AppHandle, t: &TabsState, arg: &str, verb: &str) -> Result<(FileEntry, String), String> {
    let bar = arg.rfind('|').ok_or_else(|| format!("{verb} needs a group: {verb} [file] | <group>"))?;
    let file = arg[..bar].trim().trim_matches('"');
    let group = arg[bar + 1..].trim().trim_matches('"').to_string();
    let entry = if file.is_empty() {
        let rendered = t.rendered_path.clone().ok_or("nothing rendered yet")?;
        t.scanned.iter().find(|f| path_eq(&f.path, &rendered)).cloned().ok_or("nothing rendered yet")?
    } else {
        resolve_for_tagging(t, &app.state::<Dirs>(), file)?
    };
    Ok((entry, group))
}

/// "group [name|all|ungrouped]" — switches the tab row to one group. With no
/// argument it changes nothing and reports the current group and the others.
pub fn cmd_group(app: &AppHandle, arg: &str) -> Result<String, String> {
    let key = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        let chips = chips(&t);
        let describe = |c: &Chip| format!("{} ({})", c.label.to_lowercase(), c.count);
        let list = chips.iter().map(describe).collect::<Vec<_>>().join(", ");
        if arg.is_empty() {
            let cur = chips.iter().find(|c| same(&c.key, &t.group)).unwrap_or(&chips[0]);
            let err = t.tags.load_error.as_ref().map(|e| format!(" — {e}")).unwrap_or_default();
            return Ok(format!("current: {}; groups: {list}{err}", describe(cur)));
        }
        let chip = chips
            .iter()
            .find(|c| c.label.eq_ignore_ascii_case(arg))
            .ok_or_else(|| format!("no group named '{arg}' with open tabs (groups: {list})"))?;
        (chip.key.clone(), describe(chip))
    };
    show_group(app, &key.0);
    Ok(key.1)
}

/// "move [file] | <group>" tags it into exactly that group (the file doesn't
/// move; "ungrouped" clears its tags). "move --file [file] | <group>" is the
/// physical move into the group's subfolder, or back for "ungrouped".
pub fn cmd_move(app: &AppHandle, arg: &str) -> Result<String, String> {
    let lower = arg.to_ascii_lowercase();
    let physical = lower.starts_with("--file") && matches!(arg.as_bytes().get(6), None | Some(b' ' | b'\t' | b'|'));
    let rest = if physical { arg[6..].trim() } else { arg };
    let (entry, group) = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        parse_file_and_group(app, &t, rest, if physical { "move --file" } else { "move" })?
    };
    if physical {
        move_to_group(app, &entry, &group)
    } else {
        tag_move(app, &entry, &group)
    }
}

/// "tag [file] | <group>" adds a group, keeping the others; "untag" removes one.
pub fn cmd_tag(app: &AppHandle, arg: &str, add: bool) -> Result<String, String> {
    let (entry, group) = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        parse_file_and_group(app, &t, arg, if add { "tag" } else { "untag" })?
    };
    if add {
        add_tag(app, &entry, &group)
    } else {
        remove_tag(app, &entry, &group)
    }
}

/// Into exactly one tagged group (or none, for "ungrouped"), leaving the folder group alone.
pub fn tag_move(app: &AppHandle, entry: &FileEntry, group: &str) -> Result<String, String> {
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    let clear = is_ungrouped_word(group);
    let name = if clear { String::new() } else { canonical(&t, &valid_name(group)?) };
    let tags = if clear || same(&name, &entry.group) { Vec::new() } else { vec![name] };
    if t.tags.set(&entry.path, &tags) {
        commit(app, &mut t)?;
    }
    Ok(describe(&t, &refreshed(&t, entry)))
}

pub fn add_tag(app: &AppHandle, entry: &FileEntry, group: &str) -> Result<String, String> {
    if is_ungrouped_word(group) {
        return Err("tag adds a group — to take a file out of all its tagged groups, use move <file> | ungrouped".into());
    }
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    let name = canonical(&t, &valid_name(group)?);
    if is_member(&t, entry, &name) {
        return Ok(format!("already in {name}: {}", describe(&t, entry)));
    }
    t.tags.add(&entry.path, &name);
    commit(app, &mut t)?;
    Ok(describe(&t, &refreshed(&t, entry)))
}

/// Out of one tagged group — not its folder group, which only moving the file changes.
pub fn remove_tag(app: &AppHandle, entry: &FileEntry, group: &str) -> Result<String, String> {
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    let name = group.trim();
    let Some(tagged) = t.tags.tags_of(&entry.path).into_iter().find(|g| same(g, name)) else {
        if !entry.group.is_empty() && same(&entry.group, name) {
            return Err(format!(
                "'{}' is in {} because it lives in that folder, not by a tag — only moving the file takes it out (move --file <file> | <group or ungrouped>)",
                entry.name, entry.group
            ));
        }
        return Err(format!("'{}' isn't tagged into '{name}' ({})", entry.name, describe(&t, entry)));
    };
    t.tags.remove(&entry.path, &tagged);
    commit(app, &mut t)?;
    Ok(describe(&t, &refreshed(&t, entry)))
}

/// The entry as the latest scan has it (an outside file only appears once tagged).
fn refreshed(t: &TabsState, entry: &FileEntry) -> FileEntry {
    t.scanned.iter().find(|f| path_eq(&f.path, &entry.path)).cloned().unwrap_or_else(|| entry.clone())
}

/// Writes the tags and redraws. The view stays where it is, so a row of tabs
/// can be filed one after another.
fn commit(app: &AppHandle, t: &mut TabsState) -> Result<(), String> {
    let saved = t.tags.save();
    scanner::rescan_locked(app, t, false);
    saved.map_err(|e| format!("the change shows, but couldn't be saved to {}: {e}", t.tags.file_path().display()))
}

/// Whether "Move file to" applies: your own file, directly in the watch folder or a group's folder.
pub fn can_move_file(watch: &Path, entry: &FileEntry) -> bool {
    if entry.origin != Origin::Mine || entry.missing {
        return false;
    }
    let dir = Path::new(&entry.path).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    path_eq(&dir, watch.to_string_lossy().trim_end_matches(['/', '\\'])) || !entry.group.is_empty()
}

/// Moves an artifact's file into a group's subfolder (created if need be), or
/// back to the watch folder for "ungrouped". Its path changes, so this is the
/// one that breaks links. Never overwrites. Pinned and closed state and tags
/// follow the file; the view stays where it is.
pub fn move_to_group(app: &AppHandle, entry: &FileEntry, group: &str) -> Result<String, String> {
    let dirs = app.state::<Dirs>();
    let watch = dirs.watch.read().unwrap().clone();
    let app_data = dirs.app_data.clone();
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();

    let name = if is_ungrouped_word(group) { String::new() } else { canonical(&t, &valid_name(group)?) };
    if entry.origin == Origin::Team {
        return Err("team artifacts are never moved — tag it instead: move <file> | <group>".into());
    }
    if !can_move_file(&watch, entry) {
        return Err("only files directly in your watch folder or one of its groups can be moved — tag it instead: move <file> | <group>".into());
    }
    if same(&name, &entry.group) {
        return Err(format!("'{}' is already in {}", entry.name, label(&entry.group)));
    }
    let dir = if name.is_empty() { watch.clone() } else { watch.join(&name) };
    let dst = dir.join(&entry.name);
    if dst.exists() {
        return Err(format!("'{}' already exists in {} — not moved", entry.name, label(&name)));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::rename(&entry.path, &dst).map_err(|e| e.to_string())?;
    let dst_s = dst.to_string_lossy().into_owned();

    if let Some(p) = t.pinned_paths.iter_mut().find(|p| path_eq(p, &entry.path)) {
        *p = dst_s.clone();
        settings::save_pinned(&app_data, &t.pinned_paths);
    }
    if let Some(at) = t.closed_at(&entry.path) {
        t.closed_remove(&entry.path);
        t.closed_set(dst_s.clone(), at);
        settings::save_closed(&app_data, &t.closed);
    }
    // Tags follow the file; a tag naming the folder it now sits in says nothing more
    let mut tags_changed = t.tags.rename(&entry.path, &dst_s);
    if !name.is_empty() {
        tags_changed |= t.tags.remove(&dst_s, &name);
    }
    if tags_changed {
        let _ = t.tags.save();
    }
    let was_current = t.selection.as_deref().is_some_and(|s| path_eq(s, &entry.path));
    scanner::rescan_locked(app, &mut t, false);
    if was_current && t.all_tabs().iter().any(|f| path_eq(&f.path, &dst_s)) {
        scanner::select_entry(app, &mut t, &dst_s);
        scanner::emit_state(app, &t);
    }
    Ok(dst_s)
}

/// Subfolders were invisible before groups existed, so anything already in one
/// (typically images belonging to some artifact) would all open as tabs at once
/// the first time. Once only, those start closed.
pub fn close_existing_group_files(app_data: &Path, watch: &Path, ignore: &IgnoreList, t: &mut TabsState, from_args: bool) {
    if from_args || settings::load_setting(app_data, "groupsSeeded").as_deref() == Some("true") {
        return;
    }
    settings::save_setting(app_data, "groupsSeeded", "true");
    for f in scanner::scan_watch_folder(watch, ignore).into_iter().filter(|f| !f.group.is_empty()) {
        if t.closed_at(&f.path).is_none() {
            t.closed_set(f.path.clone(), f.last_write);
        }
    }
    settings::save_closed(app_data, &t.closed);
}

/// The tag store's own file is the viewer's bookkeeping, not an artifact.
pub fn is_tag_store(name: &str) -> bool {
    name.eq_ignore_ascii_case(FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(path: &str, group: &str, origin: Origin) -> FileEntry {
        FileEntry {
            path: path.into(),
            name: Path::new(path).file_name().unwrap().to_string_lossy().into(),
            last_write: Local::now(),
            origin,
            group: group.into(),
            missing: false,
        }
    }

    fn state() -> TabsState {
        let mut t = TabsState::default();
        t.group = ALL.into();
        t.scanned = vec![
            e("/w/a.md", "", Origin::Mine),
            e("/w/web/b.md", "web", Origin::Mine),
            e("/t/c.md", "", Origin::Team),
        ];
        t.folder_group_names = vec!["web".into()];
        t
    }

    #[test]
    fn chips_count_open_tabs_per_group() {
        let t = state();
        let c = chips(&t);
        let labels: Vec<String> = c.iter().map(|c| format!("{}:{}", c.label, c.count)).collect();
        assert_eq!(labels, vec!["All:2", "Ungrouped:1", "web:1"]);
        assert!(bar_visible(&c));
        assert!(c[0].current);
    }

    #[test]
    fn rows_follow_the_current_group() {
        let mut t = state();
        assert!(in_main_row(&t, &t.scanned[0].clone()));
        assert!(!in_main_row(&t, &t.scanned[2].clone()), "team stays in its row under All");
        t.group = "WEB".into();
        assert!(!in_main_row(&t, &t.scanned[0].clone()));
        assert!(in_main_row(&t, &t.scanned[1].clone()), "case-insensitive");
        t.group = UNGROUPED.into();
        assert!(in_main_row(&t, &t.scanned[0].clone()));
        assert!(!in_main_row(&t, &t.scanned[1].clone()));
    }

    #[test]
    fn names_are_checked() {
        assert!(valid_name(" web ").is_ok());
        for bad in ["", "all", "Ungrouped", "a/b", ".hidden", "x.", "*"] {
            assert!(valid_name(bad).is_err(), "{bad}");
        }
    }

    #[cfg(unix)] // Unix path shapes
    #[test]
    fn resolve_prefers_watch_folder_then_newest_own() {
        let t = state();
        let w = Path::new("/w");
        assert_eq!(resolve_artifact(&t, w, "b.md").unwrap().path, "/w/web/b.md");
        assert_eq!(resolve_artifact(&t, w, "web/b.md").unwrap().path, "/w/web/b.md");
        assert_eq!(resolve_artifact(&t, w, "c.md").unwrap().origin as u8, Origin::Team as u8);
        assert!(resolve_artifact(&t, w, "nope.md").is_err());
    }
}
