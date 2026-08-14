using System.IO;
using System.Text;

namespace ArtifactViewer;

/// <summary>
/// One file's worth of search result: where the first match is, what it looks
/// like, and how many there are in the file. Only the first is located — the
/// sidebar shows one line per file, and landing on the file is the job. Once
/// you're there, the in-document search you already have takes over.
/// </summary>
public record SearchHit(string Path, int Line, string Snippet, int Count);

/// <summary>
/// Plain substring search across artifact files. Pure and UI-free, like
/// <see cref="Renderers"/>: nothing here touches WPF or WebView2, so it runs on a
/// background thread without ceremony and is cheap to put under test.
///
/// Deliberately *not* an index. The watch folder is a scratchpad holding tens to
/// low hundreds of small text files, and a cold grep over that is a few
/// milliseconds — an index would be a cache to invalidate, a file to corrupt, and
/// a startup cost, in exchange for nothing anybody could perceive. If a folder
/// ever gets big enough for that trade to flip, the guards below (size cap, binary
/// sniff, cancellation) are what stop it hurting in the meantime.
///
/// Which files are worth searching is policy and stays in MainWindow, the same
/// split Renderers uses: it decides what to hand over, this decides what's in it.
/// </summary>
internal static class Search
{
    /// <summary>
    /// Past this a file is a data dump, not an artifact somebody is trying to find
    /// again by a phrase they remember. Skipping it keeps a stray 200 MB log from
    /// making every keystroke stutter.
    /// </summary>
    internal const long MaxFileBytes = 4 * 1024 * 1024;

    /// <summary>Long enough to recognise the line, short enough for a sidebar row.</summary>
    private const int SnippetMax = 110;

    /// <summary>Characters of context kept before the match when a line is trimmed.</summary>
    private const int SnippetLead = 28;

    private const int BinarySniffBytes = 8000;

    /// <summary>
    /// Shortest query worth running across the folder. One or two characters match
    /// most of everything, so the result is a list as long as the file list and a
    /// read of every file to produce it.
    /// </summary>
    internal const int MinQueryLength = 3;

    /// <summary>
    /// Finds <paramref name="query"/> in one file, case-insensitively. Returns null
    /// for no match and for every unreadable case — a file being rewritten by Claude
    /// mid-search is normal here, not exceptional, so it drops out of the results
    /// rather than failing the search.
    /// </summary>
    internal static SearchHit? InFile(string path, string query, CancellationToken ct)
    {
        if (string.IsNullOrEmpty(query)) return null;

        try
        {
            var info = new FileInfo(path);
            if (!info.Exists || info.Length == 0 || info.Length > MaxFileBytes) return null;

            // ReadWrite | Delete: the watch folder is written by other processes by
            // design. Sharing everything means a search never blocks a write, and
            // never throws just because Claude happened to be saving.
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read,
                                              FileShare.ReadWrite | FileShare.Delete);
            if (LooksBinary(stream)) return null;
            stream.Position = 0;

            using var reader = new StreamReader(stream, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);

            var lineNo = 0;
            var total = 0;
            var firstLine = 0;
            string? firstSnippet = null;

            while (reader.ReadLine() is { } line)
            {
                lineNo++;
                // Cancellation is checked per block of lines rather than per line:
                // the check is cheap but not free, and a keystroke can afford 64 lines.
                if ((lineNo & 0x3F) == 0) ct.ThrowIfCancellationRequested();

                var at = line.IndexOf(query, StringComparison.OrdinalIgnoreCase);
                if (at < 0) continue;

                total += CountOccurrences(line, query, at);
                if (firstSnippet is null)
                {
                    firstLine = lineNo;
                    firstSnippet = Snippet(line, at);
                }
            }

            return firstSnippet is null ? null : new SearchHit(path, firstLine, firstSnippet, total);
        }
        catch (OperationCanceledException) { throw; }
        catch (Exception) { return null; }
    }

    private static int CountOccurrences(string line, string query, int firstAt)
    {
        var count = 0;
        var from = firstAt;
        while (from >= 0)
        {
            count++;
            var next = from + query.Length;
            // IndexOf throws rather than returning -1 when the start index is past
            // the end, which a match ending exactly at the line's end produces.
            if (next > line.Length) break;
            from = line.IndexOf(query, next, StringComparison.OrdinalIgnoreCase);
        }
        return count;
    }

    /// <summary>
    /// The matching line, trimmed to fit a sidebar row with the match kept visible.
    /// A hit 400 characters into a minified line is still a hit worth showing.
    /// </summary>
    internal static string Snippet(string line, int at)
    {
        // Tabs render as a single glyph of unpredictable width in a WPF TextBlock,
        // so a snippet from an indented code block would come out ragged.
        var flat = line.Replace('\t', ' ');
        var lead = flat.Length - flat.TrimStart().Length;
        flat = flat.Trim();
        at = Math.Clamp(at - lead, 0, Math.Max(0, flat.Length - 1));

        if (flat.Length <= SnippetMax) return flat;

        var start = Math.Max(0, at - SnippetLead);
        var length = Math.Min(SnippetMax, flat.Length - start);
        var window = flat.Substring(start, length);

        return (start > 0 ? "…" : "") + window + (start + length < flat.Length ? "…" : "");
    }

    /// <summary>
    /// A NUL byte in the first few KB means this isn't text, whatever its extension
    /// says — a .csv that is really a database export, a .log that is a core dump.
    /// UTF-16 is full of NULs and genuinely is text, so a BOM overrides the sniff.
    /// </summary>
    private static bool LooksBinary(Stream stream)
    {
        var buffer = new byte[BinarySniffBytes];
        var read = stream.Read(buffer, 0, buffer.Length);
        if (read == 0) return true;

        // UTF-16 LE/BE byte order marks
        if (read >= 2 && ((buffer[0] == 0xFF && buffer[1] == 0xFE) ||
                          (buffer[0] == 0xFE && buffer[1] == 0xFF))) return false;

        return Array.IndexOf(buffer, (byte)0, 0, read) >= 0;
    }
}
