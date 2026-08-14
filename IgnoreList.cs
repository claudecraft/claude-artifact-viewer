using System.Text.RegularExpressions;

namespace ArtifactViewer;

/// <summary>
/// Filename patterns that keep sync litter out of the viewer. Noted as missing in
/// the v1.4.0 release: a shared Dropbox or Syncthing folder makes conflicted copies
/// of its own accord, and until now each one got a tab like a real artifact.
///
/// Only litter that keeps a *supported extension* actually needs a rule here —
/// `report.md~` and `.~lock.report.docx#` are already excluded because nothing maps
/// those extensions. The ones that matter are the formats that preserve the
/// original name: Dropbox's "(conflicted copy)", Syncthing's ".sync-conflict-", and
/// Office's "~$" owner files, which really are .docx and really would open.
///
/// Glob syntax rather than regex because these end up in settings.json, typed by
/// hand, next to a filename someone is looking at in Explorer.
/// </summary>
internal sealed class IgnoreList
{
    /// <summary>
    /// On unless "ignoreDefaults": "false". Deliberately conservative: every pattern
    /// here names a file some *other* program created as a byproduct. Nothing that a
    /// person might plausibly have named their own artifact is on this list —
    /// "report (1).md" is a Google Drive duplicate and also just a file people make,
    /// so it stays visible and is left for the user to add if they want it gone.
    /// </summary>
    internal static readonly string[] Defaults =
    {
        "*conflicted copy*",      // Dropbox: report (Sam's conflicted copy 2026-08-14).md
        "*.sync-conflict-*",      // Syncthing: report.sync-conflict-20260814-120000-AB1CD2.md
        "~$*",                    // Word/Excel owner files — really are .docx/.xlsx
        ".~lock.*",               // LibreOffice
        ".DS_Store",              // a colleague on a Mac sharing the team folder
        "desktop.ini",
        "Thumbs.db",
        "*.tmp",
        "*.temp",
        "*.part",
        "*.partial",
        "*.crdownload",           // a browser still downloading into the folder
        "*.download",
        ".goutputstream-*",
    };

    private readonly Regex[] _rules;
    private IgnoreList(Regex[] rules) => _rules = rules;

    /// <summary>Nothing ignored — the shape used when everything is switched off.</summary>
    internal static readonly IgnoreList Empty = new(Array.Empty<Regex>());

    internal int Count => _rules.Length;

    /// <summary>
    /// Builds the list from the defaults plus whatever "ignore" holds in settings.json,
    /// as semicolon-separated globs (`*.bak; draft-*`). Semicolons rather than commas
    /// because commas are legal, and common, in filenames.
    /// </summary>
    internal static IgnoreList Build(string? configured, bool useDefaults)
    {
        var patterns = new List<string>();
        if (useDefaults) patterns.AddRange(Defaults);

        if (!string.IsNullOrWhiteSpace(configured))
            patterns.AddRange(configured
                .Split(new[] { ';', '\n', '\r' }, StringSplitOptions.RemoveEmptyEntries |
                                                  StringSplitOptions.TrimEntries));

        var rules = new List<Regex>(patterns.Count);
        foreach (var pattern in patterns)
        {
            // A malformed pattern is one bad line in a config file, not a reason to
            // stop watching the folder — skip it and keep the rest.
            try { rules.Add(Compile(pattern)); }
            catch (Exception) { /* unusable pattern: ignored, rather than fatal */ }
        }
        return rules.Count == 0 ? Empty : new IgnoreList(rules.ToArray());
    }

    /// <summary>Matches against the file's name only — these patterns never span folders.</summary>
    internal bool Ignores(string fileName) => _rules.Any(r => r.IsMatch(fileName));

    /// <summary>
    /// `*` and `?` as Explorer means them, everything else literal. Anchored, so
    /// `*.tmp` doesn't quietly match `notes.tmp.md`.
    /// </summary>
    internal static Regex Compile(string glob) =>
        new("^" + Regex.Escape(glob).Replace("\\*", ".*").Replace("\\?", ".") + "$",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
}
