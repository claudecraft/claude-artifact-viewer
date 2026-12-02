using System.IO;
using System.Text.Encodings.Web;
using System.Text.Json;

namespace ArtifactViewer;

/// <summary>
/// Tagged group membership, kept in <c>.groups.json</c> in the watch folder.
/// <para>
/// A folder group needs nothing stored: the file's location says it. A tag is the
/// other way into a group, for a file that can't or shouldn't move — something a
/// note links to by full path, a file in a second group, or a file that lives
/// outside the watch folder altogether. The file stays where it is and the tag
/// records the membership.
/// </para>
/// <para>
/// Keys are paths relative to the watch folder, with forward slashes, for files
/// inside it (so the folder can move without breaking every key), and absolute
/// paths for anything else. The file is small, hand-editable, and re-read whenever
/// its text changes, so Claude can edit it directly as well as through commands.
/// </para>
/// </summary>
internal sealed class GroupTags {
    internal const string FileName = ".groups.json";

    // key → groups, in the order they were added
    private readonly Dictionary<string, List<string>> _tags = new(StringComparer.OrdinalIgnoreCase);
    private string _watchDir;

    // The file's text as of the last read or write. A rescan re-reads the file and
    // compares: equal means nothing changed, which is also how the viewer's own
    // writes are recognised and skipped.
    private string? _lastText;

    internal GroupTags(string watchDir) {
        _watchDir = watchDir;
    }

    internal string FilePath => Path.Combine(_watchDir, FileName);

    /// <summary>Why the last read failed, while the tags from before it stay in use; null when it read cleanly.</summary>
    internal string? LoadError { get; private set; }

    /// <summary>Every tagged file, as a full path.</summary>
    internal List<string> Paths => _tags.Keys.Select(PathFor).ToList();

    /// <summary>Every group named by a tag, duplicates included.</summary>
    internal IEnumerable<string> Groups => _tags.Values.SelectMany(g => g);

    /// <summary>The watch folder changed: its own .groups.json applies from now on.</summary>
    internal void Rebase(string watchDir) {
        _watchDir = watchDir;
        _tags.Clear();
        _lastText = null;
        LoadError = null;
    }

    /// <summary>
    /// Re-reads the file if its text differs from the last read or write. True when
    /// the tags changed. A file that doesn't parse (half-written by hand, say) keeps
    /// the previous tags in force and reports why in <see cref="LoadError"/>.
    /// </summary>
    internal bool ReloadIfChanged() {
        string? text;
        try {
            text = File.Exists(FilePath) ? File.ReadAllText(FilePath) : null;
        } catch (Exception) {
            return false;   // locked mid-write: the write's own change event brings us back
        }
        if (text == _lastText) {
            return false;
        }
        _lastText = text;

        if (text is null) {
            LoadError = null;
            var had = _tags.Count > 0;
            _tags.Clear();
            return had;
        }

        Dictionary<string, List<string>> parsed;
        try {
            parsed = Parse(text);
        } catch (Exception ex) {
            LoadError = $"{FileName} couldn't be read ({ex.Message}); the tags from before are still in use";
            return false;
        }
        LoadError = null;
        _tags.Clear();
        foreach (var (key, groups) in parsed) {
            _tags[key] = groups;
        }
        return true;
    }

    private Dictionary<string, List<string>> Parse(string text) {
        var result = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
        if (string.IsNullOrWhiteSpace(text)) {
            return result;
        }
        using var doc = JsonDocument.Parse(text, new JsonDocumentOptions {
            AllowTrailingCommas = true,
            CommentHandling = JsonCommentHandling.Skip
        });
        if (doc.RootElement.ValueKind != JsonValueKind.Object) {
            throw new InvalidOperationException("expected an object at the top level");
        }
        if (!doc.RootElement.TryGetProperty("tags", out var tags) || tags.ValueKind == JsonValueKind.Null) {
            return result;
        }
        if (tags.ValueKind != JsonValueKind.Object) {
            throw new InvalidOperationException("\"tags\" should be an object of path → [groups]");
        }

        foreach (var prop in tags.EnumerateObject()) {
            var key = Normalize(prop.Name);
            if (key is null) {
                continue;   // not a usable path: one bad line shouldn't cost the rest
            }
            var groups = prop.Value.ValueKind switch {
                JsonValueKind.Array => prop.Value.EnumerateArray()
                    .Where(v => v.ValueKind == JsonValueKind.String)
                    .Select(v => v.GetString()!.Trim()),
                JsonValueKind.String => new[] { prop.Value.GetString()!.Trim() },
                _ => Enumerable.Empty<string>()
            };
            if (!result.TryGetValue(key, out var list)) {
                list = new List<string>();
            }
            foreach (var g in groups) {
                if (g.Length > 0 && !list.Contains(g, StringComparer.OrdinalIgnoreCase)) {
                    list.Add(g);
                }
            }
            if (list.Count > 0) {
                result[key] = list;
            }
        }
        return result;
    }

    /// <summary>
    /// Writes the file atomically: a temporary file beside it, then a replace, so a
    /// reader (Claude, or this app's own rescan) never sees half of it.
    /// </summary>
    internal void Save() {
        var ordered = _tags
            .OrderBy(kv => kv.Key, StringComparer.OrdinalIgnoreCase)
            .ToDictionary(kv => kv.Key, kv => kv.Value);
        var text = JsonSerializer.Serialize(new { version = 1, tags = ordered }, new JsonSerializerOptions {
            WriteIndented = true,
            // Paths and group names are written as typed rather than \u-escaped
            Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping
        });
        var tmp = FilePath + ".tmp";
        File.WriteAllText(tmp, text);
        File.Move(tmp, FilePath, overwrite: true);
        _lastText = text;
        LoadError = null;
    }

    internal IReadOnlyList<string> TagsOf(string path) =>
        _tags.TryGetValue(KeyFor(path), out var groups) ? groups : Array.Empty<string>();

    /// <summary>Replaces a file's tags. True when that changed anything.</summary>
    internal bool Set(string path, IEnumerable<string> groups) {
        var key = KeyFor(path);
        var list = new List<string>();
        foreach (var g in groups) {
            if (!list.Contains(g, StringComparer.OrdinalIgnoreCase)) {
                list.Add(g);
            }
        }
        var current = _tags.TryGetValue(key, out var had) ? had : new List<string>();
        if (current.Count == list.Count && current.Zip(list).All(p => string.Equals(p.First, p.Second, StringComparison.Ordinal))) {
            return false;
        }
        if (list.Count == 0) {
            _tags.Remove(key);
        } else {
            _tags[key] = list;
        }
        return true;
    }

    internal bool Add(string path, string group) {
        var current = TagsOf(path);
        if (current.Contains(group, StringComparer.OrdinalIgnoreCase)) {
            return false;
        }
        return Set(path, current.Append(group));
    }

    internal bool Remove(string path, string group) {
        var current = TagsOf(path);
        if (!current.Contains(group, StringComparer.OrdinalIgnoreCase)) {
            return false;
        }
        return Set(path, current.Where(g => !string.Equals(g, group, StringComparison.OrdinalIgnoreCase)));
    }

    /// <summary>
    /// Follows a rename: a tagged file, or a folder holding tagged files. True when
    /// any key changed. Two keys landing on one path merge their groups.
    /// </summary>
    internal bool Rename(string oldPath, string newPath) {
        var changed = false;
        foreach (var key in _tags.Keys.ToList()) {
            var full = PathFor(key);
            string? moved = null;
            if (string.Equals(full, oldPath, StringComparison.OrdinalIgnoreCase)) {
                moved = newPath;
            } else if (IsUnder(full, oldPath)) {
                moved = Path.Combine(newPath, full[(oldPath.TrimEnd('\\', '/').Length + 1)..]);
            }
            if (moved is null) {
                continue;
            }

            var groups = _tags[key];
            _tags.Remove(key);
            var newKey = KeyFor(moved);
            if (_tags.TryGetValue(newKey, out var existing)) {
                foreach (var g in groups.Where(g => !existing.Contains(g, StringComparer.OrdinalIgnoreCase))) {
                    existing.Add(g);
                }
            } else {
                _tags[newKey] = groups;
            }
            changed = true;
        }
        return changed;
    }

    /// <summary>
    /// Drops the tags of files inside the watch folder that are no longer there.
    /// Files outside it are left alone: a missing one stays listed, greyed, because
    /// a network share being offline is not the file being gone.
    /// </summary>
    internal bool PruneMissingInside() {
        if (!Directory.Exists(_watchDir)) {
            return false;   // the folder itself is unreachable: that's not every file deleted
        }
        var gone = _tags.Keys
            .Where(k => !Path.IsPathRooted(k))
            .Where(k => !File.Exists(PathFor(k)))
            .ToList();
        foreach (var key in gone) {
            _tags.Remove(key);
        }
        return gone.Count > 0;
    }

    /// <summary>Relative with forward slashes inside the watch folder; the absolute path anywhere else.</summary>
    internal string KeyFor(string fullPath) =>
        IsUnder(fullPath, _watchDir)
            ? Path.GetRelativePath(_watchDir, fullPath).Replace('\\', '/')
            : fullPath;

    internal string PathFor(string key) =>
        Path.IsPathRooted(key)
            ? key
            : Path.GetFullPath(Path.Combine(_watchDir, key.Replace('/', Path.DirectorySeparatorChar)));

    /// <summary>A key as written in the file, in the form this class keeps it; null if it isn't a path at all.</summary>
    private string? Normalize(string key) {
        try {
            var trimmed = key.Trim();
            if (trimmed.Length == 0) {
                return null;
            }
            var full = Path.IsPathRooted(trimmed)
                ? Path.GetFullPath(trimmed)
                : Path.GetFullPath(Path.Combine(_watchDir, trimmed.Replace('/', Path.DirectorySeparatorChar)));
            return KeyFor(full);
        } catch (Exception) {
            return null;
        }
    }

    internal static bool IsUnder(string path, string dir) {
        var prefix = dir.TrimEnd('\\', '/') + Path.DirectorySeparatorChar;
        return path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase);
    }
}
