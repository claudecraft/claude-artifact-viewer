//! Filename patterns that keep sync litter out of the viewer: a port of the
//! Windows IgnoreList (IgnoreList.cs). A shared Dropbox or Syncthing folder
//! makes conflicted copies of its own accord, and without this each one gets a
//! tab like a real artifact.
//!
//! Only litter that keeps a *supported extension* needs a rule: `report.md~`
//! is already excluded because nothing maps that extension. The ones that
//! matter keep the original name: Dropbox's "(conflicted copy)", Syncthing's
//! ".sync-conflict-", and Office's "~$" owner files, which really are .docx.
//!
//! Glob syntax (`*`, `?`) rather than regex, because these end up in
//! settings.json typed by hand — the same `ignore` / `ignoreDefaults` keys as
//! Windows, so one settings file means the same thing on both.

/// On unless "ignoreDefaults": "false". Every pattern names a file some
/// *other* program created as a byproduct; nothing a person might plausibly
/// have named their own artifact is on the list.
pub const DEFAULTS: &[&str] = &[
    "*conflicted copy*", // Dropbox: report (Sam's conflicted copy 2026-08-14).md
    "*.sync-conflict-*", // Syncthing
    "~$*",               // Word/Excel owner files — really are .docx/.xlsx
    ".~lock.*",          // LibreOffice
    ".DS_Store",
    "desktop.ini",
    "Thumbs.db",
    "*.tmp",
    "*.temp",
    "*.part",
    "*.partial",
    "*.crdownload", // a browser still downloading into the folder
    "*.download",
    ".goutputstream-*",
];

#[derive(Default, Clone)]
pub struct IgnoreList {
    /// Lowercased patterns; matching is case-insensitive like Explorer/Finder.
    rules: Vec<Vec<char>>,
}

impl IgnoreList {
    /// The defaults plus whatever "ignore" holds, as semicolon-separated globs
    /// (`*.bak; draft-*`). Semicolons, not commas: commas are common in filenames.
    pub fn build(configured: Option<&str>, use_defaults: bool) -> Self {
        let mut patterns: Vec<String> = Vec::new();
        if use_defaults {
            patterns.extend(DEFAULTS.iter().map(|s| s.to_string()));
        }
        if let Some(c) = configured {
            patterns.extend(
                c.split([';', '\n', '\r'])
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
            );
        }
        Self {
            rules: patterns.iter().map(|p| p.to_lowercase().chars().collect()).collect(),
        }
    }

    /// Reads the two settings the way the Windows build does.
    pub fn from_settings(app_data: &std::path::Path) -> Self {
        let configured = crate::settings::load_setting(app_data, "ignore");
        let defaults = !crate::settings::load_setting(app_data, "ignoreDefaults")
            .is_some_and(|v| v.eq_ignore_ascii_case("false"));
        Self::build(configured.as_deref(), defaults)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Matches the file's name only; patterns never span folders. Anchored, so
    /// `*.tmp` doesn't quietly match `notes.tmp.md`.
    pub fn ignores(&self, file_name: &str) -> bool {
        let name: Vec<char> = file_name.to_lowercase().chars().collect();
        self.rules.iter().any(|r| glob_match(r, &name))
    }
}

/// `*` any run, `?` one character, everything else literal. Iterative with
/// single-star backtracking, so a pathological name can't blow up.
fn glob_match(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, n));
            p += 1;
        } else if let Some((sp, sn)) = star {
            p = sp + 1;
            n = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_catch_sync_litter_only() {
        let l = IgnoreList::build(None, true);
        assert!(l.ignores("report (Sam's conflicted copy 2026-08-14).md"));
        assert!(l.ignores("report.sync-conflict-20260814-120000-AB1CD2.md"));
        assert!(l.ignores("~$proposal.docx"));
        assert!(l.ignores(".DS_Store"));
        assert!(l.ignores("THUMBS.DB"), "case-insensitive");
        assert!(!l.ignores("report (1).md"), "a file people make themselves");
        assert!(!l.ignores("notes.tmp.md"), "anchored");
        assert!(!l.ignores("report.md"));
    }

    #[test]
    fn configured_patterns_add_or_replace() {
        let l = IgnoreList::build(Some("*.bak; draft-* ;;"), true);
        assert_eq!(l.len(), DEFAULTS.len() + 2);
        assert!(l.ignores("old.bak"));
        assert!(l.ignores("Draft-plan.md"));
        let only = IgnoreList::build(Some("draft-*"), false);
        assert!(!only.ignores("~$proposal.docx"));
        assert!(only.ignores("draft-x.md"));
    }

    #[test]
    fn glob_edges() {
        let m = |p: &str, n: &str| glob_match(&p.chars().collect::<Vec<_>>(), &n.chars().collect::<Vec<_>>());
        assert!(m("a?c", "abc"));
        assert!(!m("a?c", "ac"));
        assert!(m("*", ""));
        assert!(m("a*b*c", "axxbyyc"));
        assert!(!m("a*b*c", "axxbyy"));
        assert!(m("*.*", "x.y"));
    }
}
