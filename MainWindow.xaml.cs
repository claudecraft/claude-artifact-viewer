using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Web.WebView2.Core;

namespace ArtifactViewer;

/// <summary>
/// Which folder an artifact came from. Origin is an attribute of the file, not of
/// the row it happens to sit in — a pinned team artifact moves to the pinned row
/// and keeps its badge — so it travels on the entry rather than on the collection.
/// </summary>
/// External is a file outside both folders, present only because it was tagged
/// into a group (a vault note, say): shown, never moved or deleted by the viewer.
public enum ArtifactOrigin { Mine, Team, External }

/// <param name="Group">
/// The folder group: the immediate subfolder of the watch folder the file sits in,
/// or "" for anything else. Filing an artifact under a project can be just writing
/// it there. Tags (.groups.json) are the other way into a group and aren't held
/// here: this one is the file's real location, which is what relative links in it
/// resolve against.
/// </param>
/// <param name="Groups">Every group it's in, folder group first, for display ("" when none).</param>
/// <param name="Missing">A tagged file that isn't at its path any more: kept, greyed, until it's back or untagged.</param>
public record FileEntry(string Path, string Name, DateTime LastWrite,
                        ArtifactOrigin Origin = ArtifactOrigin.Mine, string Group = "",
                        string Groups = "", bool Missing = false)
{
    /// <summary>The sidebar's second line: when it was written, or that it's gone.</summary>
    public string When => Missing ? "missing" : LastWrite.ToString("MMM d, h:mm:ss tt");
}

/// <summary>A chip in the group switcher: "*" for everything, "" for ungrouped, else the folder name.</summary>
public record GroupChip(string Key, string Label, int Count);

/// <summary>
/// A sidebar row. The search fields are null on an ordinary row and populated when
/// the row is there because the query was found *inside* the file — one shape for
/// both, so the list doesn't have to be rebuilt into a different control to show
/// results.
/// </summary>
public record SidebarItem(FileEntry Entry, bool IsClosed,
                          string? Snippet = null, int Line = 0, int Hits = 0)
{
    /// <summary>Where the first match is, and whether there are more. Null when this row isn't a hit.</summary>
    public string? HitLabel => Snippet is null
        ? null
        : Hits > 1 ? $"line {Line} · {Hits} matches" : $"line {Line}";
}

public partial class MainWindow : Window
{
    // Everything rendered through the code shell — which is about presentation, not
    // about being code: .log, .txt and .json are here because Chromium's native view
    // of a plain-text file is unstyled black-on-white with a "Pretty-print" checkbox,
    // jarring against the app's own chrome. The shell gives them the dark page and
    // highlighting the rest of the viewer already has.
    private static readonly string[] CodeExtensions =
    {
        ".py", ".js", ".ts", ".jsx", ".tsx", ".cs", ".sql", ".yaml", ".yml",
        ".toml", ".xml", ".log", ".txt", ".json", ".ps1", ".sh", ".bat", ".cmd",
        ".c", ".cpp", ".h", ".java", ".rb", ".go", ".rs", ".php", ".css",
        ".ini", ".cfg", ".conf"
    };

    // Artifacts whose source is worth putting on the clipboard as text — the point is
    // getting a script or a table out of the viewer and into something else (SSMS, an
    // editor, an email). Binary and rendered-only formats are excluded; images copy as
    // an image instead, and .pdf/.docx/.xlsx/media copy as nothing.
    private static readonly string[] TextCopyExtensions = new[]
    {
        ".md", ".markdown", ".csv", ".tsv", ".html", ".htm", ".svg", ".ipynb"
    }.Concat(CodeExtensions).ToArray();

    // Artifacts whose bytes are worth grepping. The same set as the copy-as-text one
    // by construction, not coincidence: "does this hold source text a person wrote,
    // and might remember a phrase from" is the same question both times.
    private static readonly string[] SearchableExtensions = TextCopyExtensions;

    private static readonly string[] ImageCopyExtensions =
    {
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"
    };

    private static readonly string[] SupportedExtensions = new[]
    {
        ".md", ".markdown", ".ipynb", ".html", ".htm", ".pdf", ".svg",
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".ico", ".avif",
        ".docx", ".xlsx", ".csv", ".tsv",
        ".mp4", ".webm", ".mp3", ".wav"
    }.Concat(CodeExtensions).ToArray();

    private string _watchDir;
    private bool _watchDirFromArgs; // per-launch override; suppresses first-run seeding
    private string? _initialFile;   // file passed on the command line, selected after the first scan
    private readonly string _renderDir;
    private readonly string _settingsPath;
    private readonly string _appDataDir;
    private FileSystemWatcher? _cmdWatcher;
    private bool _processingCommand;
    private readonly ObservableCollection<FileEntry> _files = new();
    private readonly ObservableCollection<FileEntry> _pinnedFiles = new();
    private readonly ObservableCollection<FileEntry> _teamFiles = new();

    // ---------- Groups ----------
    // A file is in a group if it lives in that group's subfolder of the watch folder,
    // or if it's tagged into it (.groups.json). The main tab row shows one group at a
    // time (or all of them); the pinned row is left alone, and a team artifact moves
    // out of the team row into the main row while its group is the one showing.
    private const string AllGroups = "*";   // not a legal folder name, so it can't collide with one
    private const string Ungrouped = "";
    private readonly ObservableCollection<GroupChip> _groupChips = new();
    private string _group = AllGroups;
    private GroupTags _tagStore;

    // Tagged files outside both watched folders get a watcher each — on the parent
    // folder, filtered to the one name — so they live-reload like everything else.
    // Capped: past the cap they still show, they just don't refresh on their own.
    private const int MaxExternalWatchers = 50;
    private readonly Dictionary<string, FileSystemWatcher> _externalWatchers = new(StringComparer.OrdinalIgnoreCase);
    private readonly HashSet<string> _unwatchedExternals = new(StringComparer.OrdinalIgnoreCase);

    // Outside files are served from a host of their own per folder, mapped on first
    // use, so relative images in an outside markdown note resolve beside it.
    private readonly Dictionary<string, string> _externalHosts = new(StringComparer.OrdinalIgnoreCase);
    // Newest write seen so far among your own tabs: what tells a rescan that something
    // new arrived, as opposed to a rescan that merely ran.
    private DateTime _latestWrite = DateTime.MinValue;

    // Opt-in second watch folder — a folder shared with colleagues (Dropbox, a
    // network share). Null until set, and while it's null nothing about the app
    // changes: no extra watcher, no third row, a greyed toolbar button.
    private string? _teamDir;
    private FileSystemWatcher? _teamWatcher;
    // Ordered so the pinned row keeps the order you pinned things in
    private readonly List<string> _pinnedPaths = new();
    private string _pinnedStatePath = "";
    private readonly ObservableCollection<SidebarItem> _allFiles = new();
    private List<FileEntry> _scanned = new();
    private FileSystemWatcher? _watcher;
    private DispatcherTimer? _debounce;
    private readonly Dictionary<string, DateTime> _closed = new(StringComparer.OrdinalIgnoreCase);
    private string _closedStatePath = "";

    // Filename patterns kept out of the scan entirely — so litter gets no tab, no
    // sidebar row, and isn't searched. Built once at startup from settings.json.
    private IgnoreList _ignore = IgnoreList.Empty;

    // ---------- Sidebar filter / folder search ----------
    // One query string drives both: the filename filter applies instantly on every
    // keystroke, and the content search follows behind on a debounce because it has
    // to read files. Results are held here rather than in the ObservableCollection,
    // so a rescan (Claude writing a file mid-search) rebuilds the list without
    // throwing away what was found.
    private string _query = "";
    private List<SearchHit> _hits = new();
    private CancellationTokenSource? _searchCts;
    private DispatcherTimer? _searchDebounce;
    private bool _searchRunning;

    private string ResolveWatchDir(string[] args)
    {
        // Command-line arg is a per-launch override and is not persisted
        if (args.Length > 1)
        {
            // Malformed paths (invalid characters, over-long) throw here rather
            // than taking the app down before a window ever exists
            try
            {
                var arg = System.IO.Path.GetFullPath(args[1]);

                // A file argument — "ArtifactViewer.exe report.md" — means "show me
                // this": watch the folder it lives in and select it once scanned.
                // Treating it as a folder used to throw on CreateDirectory.
                if (File.Exists(arg))
                {
                    _initialFile = arg;
                    var parent = System.IO.Path.GetDirectoryName(arg);
                    if (!string.IsNullOrEmpty(parent))
                    {
                        _watchDirFromArgs = true;
                        return parent;
                    }
                }
                else
                {
                    // Folder, existing or to be created. Created here rather than
                    // left to the caller so an unusable path (.NET's GetFullPath
                    // accepts '?' and '|', which CreateDirectory then rejects)
                    // fails inside this try instead of taking the app down.
                    Directory.CreateDirectory(arg);
                    _watchDirFromArgs = true;
                    return arg;
                }
            }
            catch (Exception) { /* unusable argument — fall back to the configured folder */ }
        }

        var configured = LoadSetting("watchDir");
        if (configured is not null)
        {
            if (Directory.Exists(configured)) return configured;

            var dlg = new Microsoft.Win32.OpenFolderDialog
            {
                Title = $"Watched folder not found ({configured}) — choose a folder to watch"
            };
            if (dlg.ShowDialog() == true)
            {
                SaveSetting("watchDir", dlg.FolderName);
                return dlg.FolderName;
            }
        }

        var fallback = System.IO.Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "claude_artifacts");
        SaveSetting("watchDir", fallback);
        return fallback;
    }

    // Bump when a vendored library is replaced — mismatched stamp re-extracts
    private const string VendoredLibsStamp = "mermaid-11.16.0 hljs-11.9.0+ps+dos";

    private static readonly string[] VendoredLibs =
        { "mermaid.min.js", "highlight.min.js", "highlight-dark.min.css",
          "powershell.min.js", "dos.min.js" };

    /// <summary>
    /// Unpacks the vendored render libraries into the render folder, where the
    /// generated pages load them from as same-origin files. Replaces what used to
    /// be CDN script tags: works offline, and a PDF export can't race a download.
    /// </summary>
    private void ExtractVendoredLibs()
    {
        var stampPath = System.IO.Path.Combine(_renderDir, "libs.stamp");
        try
        {
            if (File.Exists(stampPath) &&
                File.ReadAllText(stampPath) == VendoredLibsStamp) return;

            var asm = System.Reflection.Assembly.GetExecutingAssembly();
            foreach (var name in VendoredLibs)
            {
                using var resource = asm.GetManifestResourceStream(name);
                if (resource is null) continue;
                using var file = new FileStream(
                    System.IO.Path.Combine(_renderDir, name), FileMode.Create, FileAccess.Write);
                resource.CopyTo(file);
            }
            File.WriteAllText(stampPath, VendoredLibsStamp);
        }
        catch (Exception)
        {
            // Degrades to unhighlighted code and a diagram error banner rather
            // than taking startup down
        }
    }

    /// <summary>
    /// Drops a welcome document into the watch folder the first time the app runs,
    /// so a new user has something rendered to look at instead of an empty window.
    /// Strictly once: deleting it must not bring it back.
    /// </summary>
    private void SeedWelcomeArtifact()
    {
        if (_watchDirFromArgs) return;          // don't write into a folder the user just pointed at
        if (LoadSetting("seeded") == "true") return;

        // Flagged before writing: if this fails, it shouldn't retry on every launch
        SaveSetting("seeded", "true");

        try
        {
            var dst = System.IO.Path.Combine(_watchDir, "welcome.md");
            if (File.Exists(dst)) return;      // never clobber a file already there

            using var resource = System.Reflection.Assembly.GetExecutingAssembly()
                .GetManifestResourceStream("welcome.md");
            if (resource is null) return;

            using var file = new FileStream(dst, FileMode.CreateNew, FileAccess.Write);
            resource.CopyTo(file);
        }
        catch (Exception) { /* a first-run nicety is never worth failing startup over */ }
    }

    private string? LoadSetting(string key)
    {
        try
        {
            if (!File.Exists(_settingsPath)) return null;
            var settings = JsonSerializer.Deserialize<Dictionary<string, string>>(File.ReadAllText(_settingsPath));
            return settings is not null && settings.TryGetValue(key, out var value) ? value : null;
        }
        catch (Exception) { return null; }
    }

    private void SaveSetting(string key, string value)
    {
        try
        {
            Dictionary<string, string>? settings = null;
            if (File.Exists(_settingsPath))
                settings = JsonSerializer.Deserialize<Dictionary<string, string>>(File.ReadAllText(_settingsPath));
            settings ??= new Dictionary<string, string>();
            settings[key] = value;
            File.WriteAllText(_settingsPath, JsonSerializer.Serialize(settings,
                new JsonSerializerOptions { WriteIndented = true }));
        }
        catch (Exception) { /* non-fatal: setting just won't persist */ }
    }

    private void LoadClosed()
    {
        try
        {
            if (!File.Exists(_closedStatePath)) return;
            var loaded = JsonSerializer.Deserialize<Dictionary<string, DateTime>>(File.ReadAllText(_closedStatePath));
            if (loaded is null) return;
            foreach (var (path, closedAt) in loaded) _closed[path] = closedAt;
        }
        catch (Exception) { /* corrupt/unreadable state file — start with nothing closed */ }
    }

    private void SaveClosed()
    {
        try
        {
            File.WriteAllText(_closedStatePath, JsonSerializer.Serialize(_closed));
        }
        catch (Exception) { /* non-fatal: worst case closes don't persist this session */ }
    }

    private static bool PathEq(string a, string b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    private bool IsPinned(string path) => _pinnedPaths.Any(p => PathEq(p, path));

    private void LoadPinned()
    {
        try
        {
            if (!File.Exists(_pinnedStatePath)) return;
            var loaded = JsonSerializer.Deserialize<List<string>>(File.ReadAllText(_pinnedStatePath));
            if (loaded is not null) _pinnedPaths.AddRange(loaded);
        }
        catch (Exception) { /* corrupt state — start with nothing pinned */ }
    }

    private void SavePinned()
    {
        try
        {
            File.WriteAllText(_pinnedStatePath, JsonSerializer.Serialize(_pinnedPaths));
        }
        catch (Exception) { /* non-fatal: pins just don't survive the session */ }
    }
    private bool _webReady;
    private string? _renderedPath;
    private DateTime _renderedWrite;

    // ShowEntry is called fire-and-forget from several places and every text renderer
    // writes the *same* file in the render folder, so two quick selections could
    // interleave at the awaits — the loser overwriting the winner's render and
    // navigating on top of it, leaving current.txt and tabs.json naming one document
    // while the screen showed another. The lock keeps one render in flight at a time
    // (two concurrent writes to one render file can also just fail); the generation
    // counter lets a superseded render drop out instead of doing work nobody sees.
    private int _showGeneration;
    private readonly SemaphoreSlim _showLock = new(1, 1);

    // Rendering is asynchronous inside the page (highlight.js, mermaid, the CDN
    // office/csv renderers), so a PDF export has to wait for it to settle.
    // Pages we generate post 'render-done'; anything Chromium renders natively
    // (images, PDFs, user-authored HTML) only gives us NavigationCompleted.
    private TaskCompletionSource<bool>? _renderSignal;
    private TaskCompletionSource<bool>? _navSignal;
    private bool _expectRenderSignal;

    // Printing these to PDF is either meaningless or a lossy round-trip
    private static readonly string[] NonPrintableExtensions =
        { ".pdf", ".mp4", ".webm", ".mp3", ".wav" };

    public MainWindow()
    {
        InitializeComponent();

        _appDataDir = ResolveAppDataDir();
        var appDataDir = _appDataDir;
        _settingsPath = System.IO.Path.Combine(appDataDir, "settings.json");

        _watchDir = ResolveWatchDir(Environment.GetCommandLineArgs());
        Directory.CreateDirectory(_watchDir);
        _tagStore = new GroupTags(_watchDir);

        _renderDir = System.IO.Path.Combine(appDataDir, "render");
        Directory.CreateDirectory(_renderDir);

        _closedStatePath = System.IO.Path.Combine(appDataDir, "closed-tabs.json");
        LoadClosed();

        _pinnedStatePath = System.IO.Path.Combine(appDataDir, "pinned-tabs.json");
        LoadPinned();

        // Before the first scan, or the litter it exists to hide gets a tab on the
        // way past. "ignoreDefaults": "false" drops the built-in patterns and keeps
        // only your own, for a folder where one of them is a real filename.
        _ignore = IgnoreList.Build(
            LoadSetting("ignore"),
            !string.Equals(LoadSetting("ignoreDefaults"), "false", StringComparison.OrdinalIgnoreCase));

        ExtractVendoredLibs();

        // Before the first Rescan, so it's simply there as the newest artifact
        SeedWelcomeArtifact();

        _teamDir = LoadSetting("teamDir") is { Length: > 0 } t && Directory.Exists(t) ? t : null;

        TabStrip.ItemsSource = _files;
        PinnedStrip.ItemsSource = _pinnedFiles;
        TeamStrip.ItemsSource = _teamFiles;
        GroupStrip.ItemsSource = _groupChips;
        _group = LoadSetting("group") ?? AllGroups;
        SideList.ItemsSource = _allFiles;
        System.Windows.Interop.ComponentDispatcher.ThreadPreprocessMessage += OnThreadPreprocessMessage;
        Loaded += MainWindow_Loaded;
    }

    /// <summary>
    /// Where settings, tab state, the render cache and the control channel live:
    /// %LOCALAPPDATA%\ArtifactViewer, unless ARTIFACTVIEWER_DATA_DIR names another
    /// folder. The override gives a second instance a state and control channel of
    /// its own (a test copy, or a demo), so it can't read or rewrite the first one's
    /// settings, tabs.json or command.txt.
    /// </summary>
    private static string ResolveAppDataDir()
    {
        var custom = Environment.GetEnvironmentVariable("ARTIFACTVIEWER_DATA_DIR");
        string dir;
        try
        {
            dir = string.IsNullOrWhiteSpace(custom)
                ? System.IO.Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "ArtifactViewer")
                : System.IO.Path.GetFullPath(custom);
            Directory.CreateDirectory(dir);
        }
        catch (Exception)
        {
            // An unusable override falls back to the normal place rather than failing startup
            dir = System.IO.Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "ArtifactViewer");
            Directory.CreateDirectory(dir);
        }
        return dir;
    }

    private async void MainWindow_Loaded(object sender, RoutedEventArgs e)
    {
        var userData = _appDataDir;
        try
        {
            var env = await CoreWebView2Environment.CreateAsync(null, userData);
            await Web.EnsureCoreWebView2Async(env);
        }
        catch (Exception ex)
        {
            // The one failure a fresh install plausibly hits: WebView2 ships with
            // Windows 11 and most 10s, but not all. Without this the window just
            // comes up blank and unexplained.
            ShowStartupFailure(ex);
            return;
        }

        Web.CoreWebView2.SetVirtualHostNameToFolderMapping(
            Renderers.VirtualHost, _watchDir, CoreWebView2HostResourceAccessKind.Allow);
        Web.CoreWebView2.SetVirtualHostNameToFolderMapping(
            Renderers.RenderHost, _renderDir, CoreWebView2HostResourceAccessKind.Allow);
        Web.CoreWebView2.Settings.AreDefaultContextMenusEnabled = true;
        Web.CoreWebView2.Settings.IsStatusBarEnabled = false;

        // WebView2 takes keyboard focus after every navigation, and Chromium then
        // eats the shortcuts: Alt+Arrow becomes browser back/forward, Ctrl+± becomes
        // browser zoom. Without this the app's own shortcuts work exactly once —
        // until the first artifact renders.
        Web.CoreWebView2.Settings.AreBrowserAcceleratorKeysEnabled = false;

        // Drops over the web content can't reach the WPF handlers (separate HWND),
        // so catch them in the page and post the file paths back to the host
        await Web.CoreWebView2.AddScriptToExecuteOnDocumentCreatedAsync("""
            window.addEventListener('dragover', e => {
                e.preventDefault();
                e.dataTransfer.dropEffect = 'copy';
            }, true);
            window.addEventListener('drop', e => {
                e.preventDefault();
                if (e.dataTransfer?.files?.length)
                    chrome.webview.postMessageWithAdditionalObjects('files-dropped', e.dataTransfer.files);
            }, true);
            """);
        Web.CoreWebView2.WebMessageReceived += Web_WebMessageReceived;
        Web.CoreWebView2.NavigationCompleted += (_, _) =>
        {
            _navSignal?.TrySetResult(true);
            ApplyZoom();
        };

        _webReady = true;

        if (double.TryParse(LoadSetting("zoom"), System.Globalization.NumberStyles.Float,
                System.Globalization.CultureInfo.InvariantCulture, out var savedZoom))
            _zoom = Math.Clamp(savedZoom, ZoomMin, ZoomMax);
        ApplyZoom();

        StartWatcher();
        StartCommandWatcher();
        UpdateTeamButton();
        CloseExistingGroupFiles();
        Rescan(selectLatest: true);

        if (_initialFile is not null)
        {
            // CmdShow already handles reopening a closed tab and selecting it
            try { CmdShow(_initialFile); }
            catch (Exception) { /* unsupported type, or deleted between launch and scan */ }
            _initialFile = null;
        }

        CleanupUpdateLeftovers();

        // Deliberately last and un-awaited: nothing about startup waits on the network
        _ = CheckForUpdateAsync();
    }

    private const string WebView2DownloadUrl =
        "https://developer.microsoft.com/microsoft-edge/webview2/";

    /// <summary>
    /// Explains a WebView2 initialization failure in the window itself, and offers
    /// the download page when the runtime is simply missing.
    /// </summary>
    private void ShowStartupFailure(Exception ex)
    {
        var missingRuntime = ex is WebView2RuntimeNotFoundException;

        Web.Visibility = Visibility.Collapsed;
        TxtEmpty.Visibility = Visibility.Visible;
        TxtEmpty.Text = missingRuntime
            ? "The Microsoft Edge WebView2 runtime isn't installed.\n\n" +
              "Artifact Viewer uses it to render artifacts.\n" +
              $"Install the Evergreen runtime from\n{WebView2DownloadUrl}\nthen restart this app."
            : $"WebView2 failed to start.\n\n{ex.Message}";
        TxtTitle.Text = missingRuntime ? "WebView2 runtime required" : "WebView2 failed to start";

        if (!missingRuntime) return;

        var answer = MessageBox.Show(this,
            "Artifact Viewer needs the Microsoft Edge WebView2 runtime, which isn't " +
            "installed on this PC.\n\nOpen the download page now?",
            "WebView2 runtime required", MessageBoxButton.YesNo, MessageBoxImage.Information);
        if (answer != MessageBoxResult.Yes) return;

        try
        {
            Process.Start(new ProcessStartInfo(WebView2DownloadUrl) { UseShellExecute = true });
        }
        catch (Exception) { /* no default browser — the URL is on screen anyway */ }
    }

    // ---------- Update check ----------
    // The check is the only network request this app makes on its own initiative.
    // It sends nothing but a User-Agent, runs once per launch, and is switched
    // off entirely by setting "checkForUpdates": "false" in settings.json. The
    // download itself only ever happens when the user clicks Update now.

    private const string ReleasesApiUrl =
        "https://api.github.com/repos/claudecraft/claude-artifact-viewer/releases/latest";
    private const string ReleasesPageUrl =
        "https://github.com/claudecraft/claude-artifact-viewer/releases/latest";

    private string? _updateTag, _updateExeUrl, _updateShaUrl;

    private async Task CheckForUpdateAsync()
    {
        if (string.Equals(LoadSetting("checkForUpdates"), "false", StringComparison.OrdinalIgnoreCase)) return;

        // Every launch, not throttled: one anonymous API call against GitHub's 60/hour
        // allowance, and Update now makes staying current cheap enough to offer often
        SaveSetting("lastUpdateCheck", DateTime.UtcNow.ToString("o"));

        try
        {
            using var http = new System.Net.Http.HttpClient { Timeout = TimeSpan.FromSeconds(8) };
            http.DefaultRequestHeaders.UserAgent.ParseAdd("ArtifactViewer");
            using var doc = JsonDocument.Parse(await http.GetStringAsync(ReleasesApiUrl));

            var tag = doc.RootElement.TryGetProperty("tag_name", out var t) ? t.GetString() : null;
            if (string.IsNullOrWhiteSpace(tag)) return;
            if (!Version.TryParse(tag.TrimStart('v', 'V'), out var latest)) return;

            var current = System.Reflection.Assembly.GetExecutingAssembly().GetName().Version;
            if (current is null || latest <= current) return;

            _updateTag = tag;
            if (doc.RootElement.TryGetProperty("assets", out var assets)
                && assets.ValueKind == JsonValueKind.Array)
            {
                foreach (var a in assets.EnumerateArray())
                {
                    var name = a.TryGetProperty("name", out var n) ? n.GetString() : null;
                    var url = a.TryGetProperty("browser_download_url", out var u) ? u.GetString() : null;
                    if (name == "ArtifactViewer.exe") _updateExeUrl = url;
                    else if (name == "ArtifactViewer.exe.sha256") _updateShaUrl = url;
                }
            }

            TxtUpdate.Text = $"Version {tag} is available — you have v{current.ToString(3)}.";
            BtnUpdateReveal.ToolTip = Environment.ProcessPath is { Length: > 0 } exe
                ? $"Show the running program in Explorer, so you know which file to replace:\n{exe}"
                : "Show the running program in Explorer";
            BtnUpdateNow.Visibility = CanSelfUpdate() ? Visibility.Visible : Visibility.Collapsed;
            UpdateBanner.Visibility = Visibility.Visible;
        }
        catch (Exception)
        {
            // Offline, rate-limited, or GitHub down: staying quiet is the right answer
        }
    }

    // ---------- Self-update ----------
    // A running exe can't be overwritten, but it can be renamed: download the new
    // exe, verify it against the published SHA-256, rename the running file to
    // .old, move the download into its place, relaunch. Settings, tabs and the
    // watched folder all live in %LOCALAPPDATA% and carry over untouched — and
    // because the path never changes, taskbar pins and shortcuts keep working.
    // A bonus over the manual route: HttpClient downloads carry no Mark-of-the-Web,
    // so updates skip the SmartScreen warning the browser download gets.

    /// <summary>Self-update needs both release assets and a writable exe location.</summary>
    private bool CanSelfUpdate()
    {
        if (_updateExeUrl is null || _updateShaUrl is null) return false;
        var exe = Environment.ProcessPath;
        if (string.IsNullOrEmpty(exe) || !File.Exists(exe)) return false;
        try
        {
            // Probe rather than inspect ACLs: Program Files installs fall back to
            // the manual buttons instead of failing mid-swap or prompting for admin
            var probe = System.IO.Path.Combine(System.IO.Path.GetDirectoryName(exe)!,
                ".av-update-probe-" + Environment.ProcessId);
            File.WriteAllText(probe, "");
            File.Delete(probe);
            return true;
        }
        catch (Exception) { return false; }
    }

    private void BtnUpdateNow_Click(object sender, RoutedEventArgs e) => _ = InstallUpdateAsync();

    private async Task InstallUpdateAsync()
    {
        var exe = Environment.ProcessPath!;
        var staged = System.IO.Path.Combine(_appDataDir, "ArtifactViewer.exe.update");
        BtnUpdateNow.IsEnabled = false;
        try
        {
            // 66 MB on hotel wifi outlives the default 100-second timeout
            using var http = new System.Net.Http.HttpClient { Timeout = TimeSpan.FromMinutes(15) };
            http.DefaultRequestHeaders.UserAgent.ParseAdd("ArtifactViewer");

            TxtUpdate.Text = $"Downloading {_updateTag}…";
            var expected = (await http.GetStringAsync(_updateShaUrl)).Trim()
                .Split(' ', '\t')[0];

            using (var response = await http.GetAsync(_updateExeUrl,
                       System.Net.Http.HttpCompletionOption.ResponseHeadersRead))
            {
                response.EnsureSuccessStatusCode();
                var total = response.Content.Headers.ContentLength;
                await using var src = await response.Content.ReadAsStreamAsync();
                await using var dst = new FileStream(staged, FileMode.Create, FileAccess.Write);
                var buffer = new byte[1 << 16];
                long done = 0, shownMb = -1;
                int read;
                while ((read = await src.ReadAsync(buffer)) > 0)
                {
                    await dst.WriteAsync(buffer.AsMemory(0, read));
                    done += read;
                    var mb = done >> 20;
                    if (mb != shownMb && total is > 0)
                    {
                        shownMb = mb;
                        TxtUpdate.Text = $"Downloading {_updateTag} — {mb} / {total >> 20} MB…";
                    }
                }
            }

            TxtUpdate.Text = "Verifying download…";
            string actual;
            await using (var f = File.OpenRead(staged))
                actual = Convert.ToHexString(
                    await System.Security.Cryptography.SHA256.HashDataAsync(f));
            if (!string.Equals(actual, expected, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("the download didn't match its published checksum");

            TxtUpdate.Text = "Installing…";
            var old = exe + ".old";
            try { File.Delete(old); } catch (Exception) { /* a previous version still exiting */ }
            if (File.Exists(old)) old = exe + "." + Environment.ProcessId + ".old";
            try { File.Move(exe, old); }
            catch (IOException) { await Task.Delay(500); File.Move(exe, old); } // AV/OneDrive brushing past
            try { File.Move(staged, exe); }
            catch (Exception)
            {
                File.Move(old, exe); // roll back rather than leave no exe at all
                throw;
            }

            TxtUpdate.Text = "Restarting…";
            Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true });
            Application.Current.Shutdown();
        }
        catch (Exception ex)
        {
            try { File.Delete(staged); } catch (Exception) { /* nothing staged */ }
            TxtUpdate.Text = $"Automatic update failed ({ex.Message}) — use Get it to update by hand.";
            BtnUpdateNow.IsEnabled = true;
        }
    }

    /// <summary>
    /// Deletes what the last self-update couldn't: the renamed .old exe (locked
    /// until the old process finished exiting) and any half-downloaded stage file.
    /// </summary>
    private void CleanupUpdateLeftovers()
    {
        try { File.Delete(System.IO.Path.Combine(_appDataDir, "ArtifactViewer.exe.update")); }
        catch (Exception) { /* nothing staged, or still writing — next launch gets it */ }

        var exe = Environment.ProcessPath;
        if (string.IsNullOrEmpty(exe)) return;
        try
        {
            foreach (var f in Directory.EnumerateFiles(
                         System.IO.Path.GetDirectoryName(exe)!,
                         System.IO.Path.GetFileName(exe) + "*.old"))
                try { File.Delete(f); } catch (Exception) { /* old process still exiting */ }
        }
        catch (Exception) { /* directory gone or unreadable — nothing to clean */ }
    }

    private void BtnUpdate_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            Process.Start(new ProcessStartInfo(ReleasesPageUrl) { UseShellExecute = true });
        }
        catch (Exception) { /* no default browser */ }
    }

    /// <summary>
    /// Opens Explorer with the running executable selected. Updating means replacing
    /// that file, and someone who downloaded the exe months ago has no idea where it
    /// went — a second copy in Downloads is the usual outcome otherwise.
    /// </summary>
    private void BtnUpdateReveal_Click(object sender, RoutedEventArgs e)
    {
        var exe = Environment.ProcessPath;
        try
        {
            if (!string.IsNullOrEmpty(exe) && File.Exists(exe))
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{exe}\"") { UseShellExecute = true });
        }
        catch (Exception) { /* Explorer unavailable — the tooltip still shows the path */ }
    }

    private void BtnUpdateDismiss_Click(object sender, RoutedEventArgs e) =>
        UpdateBanner.Visibility = Visibility.Collapsed;

    // ---------- Watching ----------

    private void StartWatcher()
    {
        _debounce = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(400) };
        _debounce.Tick += (_, _) => { _debounce.Stop(); Rescan(selectLatest: false); };

        // Subdirectories are groups, and DirectoryName catches one being renamed or
        // removed. Only the first level is scanned; anything deeper costs a rescan
        // that finds nothing new.
        _watcher = new FileSystemWatcher(_watchDir)
        {
            NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName
                         | NotifyFilters.LastWrite | NotifyFilters.Size,
            IncludeSubdirectories = true,
            EnableRaisingEvents = true
        };
        FileSystemEventHandler onChange = (_, _) => Dispatcher.Invoke(BumpDebounce);
        _watcher.Created += onChange;
        _watcher.Changed += onChange;
        _watcher.Deleted += onChange;
        // A rename inside the folder carries its tags along (a deletion is noticed by
        // the rescan instead, so a save done as delete-then-rename doesn't lose them)
        _watcher.Renamed += (_, e) => Dispatcher.Invoke(() =>
        {
            FollowRename(e.OldFullPath, e.FullPath);
            BumpDebounce();
        });

        StartTeamWatcher();
    }

    /// <summary>
    /// Moves tags with a renamed file or folder inside the watch folder. Only to a
    /// name the viewer can show, or a folder: an editor that renames the original to
    /// a backup (report.md → report.md.bak) before writing it again shouldn't take
    /// the tags with it.
    /// </summary>
    private void FollowRename(string oldPath, string newPath)
    {
        var isDir = Directory.Exists(newPath);
        if (!isDir && !SupportedExtensions.Contains(System.IO.Path.GetExtension(newPath).ToLowerInvariant())) return;
        if (_tagStore.Rename(oldPath, newPath)) TrySaveTags();
    }

    private void TrySaveTags()
    {
        try { _tagStore.Save(); }
        catch (Exception) { /* the next change retries; in memory it's already right */ }
    }

    /// <summary>
    /// Watches the team folder, if one is configured. Separate watcher rather than a
    /// recursive one: the folders are unrelated paths, and a shared folder is somebody
    /// else's disk as far as reliability goes — losing it shouldn't take the main
    /// watcher with it. Shares the debounce, so a burst across both folders is one rescan.
    /// </summary>
    private void StartTeamWatcher()
    {
        _teamWatcher?.Dispose();
        _teamWatcher = null;
        if (_teamDir is null || !Directory.Exists(_teamDir)) return;

        try
        {
            _teamWatcher = new FileSystemWatcher(_teamDir)
            {
                NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.Size,
                IncludeSubdirectories = false,
                EnableRaisingEvents = true
            };
            FileSystemEventHandler onChange = (_, _) => Dispatcher.Invoke(BumpDebounce);
            _teamWatcher.Created += onChange;
            _teamWatcher.Changed += onChange;
            _teamWatcher.Deleted += onChange;
            _teamWatcher.Renamed += (_, _) => Dispatcher.Invoke(BumpDebounce);
        }
        catch (Exception)
        {
            // An unreachable share shouldn't stop the app: the folder simply
            // contributes nothing until the next rescan finds it again.
            _teamWatcher = null;
        }
    }

    private void BumpDebounce()
    {
        _debounce!.Stop();
        _debounce.Start();
    }

    private static List<FileEntry> ScanFolder(string dir, ArtifactOrigin origin, IgnoreList ignore,
                                              string group = Ungrouped) =>
        Directory.EnumerateFiles(dir)
            .Where(f => SupportedExtensions.Contains(System.IO.Path.GetExtension(f).ToLowerInvariant()))
            // The tag store is the viewer's own bookkeeping, not an artifact — skipped
            // always, whatever the ignore settings say
            .Where(f => !string.Equals(System.IO.Path.GetFileName(f), GroupTags.FileName, StringComparison.OrdinalIgnoreCase))
            // Filtered here rather than at display time so an ignored file is absent
            // from everything downstream — no tab, no sidebar row, not searched, and
            // no closed/pinned state accruing against a name that will never show.
            .Where(f => !ignore.Ignores(System.IO.Path.GetFileName(f)))
            .Select(f => new FileInfo(f))
            .OrderBy(fi => fi.LastWriteTime)
            .Select(fi => new FileEntry(fi.FullName, fi.Name, fi.LastWriteTime, origin, group))
            .ToList();

    /// <summary>
    /// The watch folder plus one level of subfolders, each subfolder a group. Hidden
    /// and dot-folders are skipped, and the ignore list applies to folder names too —
    /// so a folder of images belonging to an HTML artifact can be kept from opening
    /// as tabs by adding its name to "ignore" in settings.json.
    /// </summary>
    private List<FileEntry> ScanWatchFolder()
    {
        var scanned = ScanFolder(_watchDir, ArtifactOrigin.Mine, _ignore);
        foreach (var dir in new DirectoryInfo(_watchDir).EnumerateDirectories())
        {
            if (dir.Name.StartsWith('.') || dir.Attributes.HasFlag(FileAttributes.Hidden)
                || _ignore.Ignores(dir.Name)) continue;
            // One unreadable subfolder shouldn't cost the rest of the scan
            try { scanned.AddRange(ScanFolder(dir.FullName, ArtifactOrigin.Mine, _ignore, dir.Name)); }
            catch (Exception) { /* contributes nothing this pass */ }
        }
        return scanned;
    }

    /// <summary>
    /// Subfolders were invisible before groups existed, so anything already sitting
    /// in one — typically images or audio belonging to some artifact — would all
    /// open as tabs at once the first time this version runs. Once only, those start
    /// closed: still in the sidebar, one click from opening, and reopened like any
    /// closed tab when rewritten.
    /// </summary>
    private void CloseExistingGroupFiles()
    {
        if (_watchDirFromArgs) return;          // a folder pointed at for one launch shows what's in it
        if (LoadSetting("groupsSeeded") == "true") return;
        SaveSetting("groupsSeeded", "true");
        try
        {
            foreach (var f in ScanWatchFolder().Where(f => f.Group.Length > 0))
                _closed.TryAdd(f.Path, f.LastWrite);
            SaveClosed();
        }
        catch (Exception) { /* they open as tabs instead — a nuisance, not a failure */ }
    }

    private void Rescan(bool selectLatest)
    {
        // Tags first: a hand edit of .groups.json arrives as just another file event.
        // One that doesn't parse leaves the previous tags in force, and says so.
        var hadError = _tagStore.LoadError;
        _tagStore.ReloadIfChanged();
        var tagError = _tagStore.LoadError is { } err && err != hadError ? err : null;

        var scanned = ScanWatchFolder();
        // A shared folder can be offline, syncing, or gone; it must never take the
        // main folder down with it, so it's scanned defensively and separately.
        if (_teamDir is not null)
        {
            try { scanned = scanned.Concat(ScanFolder(_teamDir, ArtifactOrigin.Team, _ignore)).ToList(); }
            catch (Exception) { /* unreachable share: contributes nothing this pass */ }
        }
        _folderGroupNames.Clear();
        foreach (var f in scanned.Where(f => f.Origin == ArtifactOrigin.Mine && f.Group.Length > 0))
            _folderGroupNames.TryAdd(f.Group, f.Group);

        // A tagged file that's gone from the watch folder takes its tags with it. Done
        // here, debounced, rather than on the Deleted event: an editor that saves by
        // deleting and renaming a temp file over it would otherwise lose them.
        if (_tagStore.PruneMissingInside()) TrySaveTags();

        // Tagged files the folder scan didn't produce: outside both folders, deeper
        // than one level, or in a folder the scan skips
        var known = new HashSet<string>(scanned.Select(f => f.Path), StringComparer.OrdinalIgnoreCase);
        foreach (var path in _tagStore.Paths)
        {
            if (known.Contains(path)) continue;
            if (TaggedEntry(path) is { } extra && known.Add(extra.Path)) scanned.Add(extra);
        }

        scanned = scanned
            .Select(f => f with { Groups = string.Join(", ", GroupsOf(f)) })
            .OrderBy(f => f.LastWrite)
            .ToList();
        SyncExternalWatchers();

        // A closed file that has since been rewritten counts as a new artifact — reopen
        // it. Not an outside one: that's a note being edited elsewhere, not Claude
        // delivering something, and closing it should stick.
        var closedChanged = false;
        foreach (var f in scanned)
            if (f.Origin != ArtifactOrigin.External
                && _closed.TryGetValue(f.Path, out var closedAt) && f.LastWrite > closedAt)
                closedChanged |= _closed.Remove(f.Path);

        // Drop state for files that are gone — but only within the folder being
        // watched. Closed and pinned state is global while a scan only sees one
        // folder, so pruning on absence alone throws away state for every other
        // folder's artifacts the moment the app is pointed somewhere else.
        var onDisk = new HashSet<string>(scanned.Select(f => f.Path), StringComparer.OrdinalIgnoreCase);
        bool GoneFromWatchedFolder(string path)
        {
            if (onDisk.Contains(path)) return false;
            var dir = System.IO.Path.GetDirectoryName(path) ?? "";
            // The team folder is watched too, so its files earn the same pruning —
            // but only while it's actually configured, or unsetting it would discard
            // the closed and pinned state of everything that came from there.
            return PathEq(dir, _watchDir.TrimEnd('\\'))
                // one level down: a file in a group
                || PathEq(System.IO.Path.GetDirectoryName(dir) ?? "", _watchDir.TrimEnd('\\'))
                || (_teamDir is not null && PathEq(dir, _teamDir.TrimEnd('\\')));
        }

        foreach (var gone in _closed.Keys.Where(GoneFromWatchedFolder).ToList())
            closedChanged |= _closed.Remove(gone);
        if (closedChanged) SaveClosed();

        if (_pinnedPaths.RemoveAll(GoneFromWatchedFolder) > 0) SavePinned();

        _scanned = scanned;
        var open = scanned.Where(f => !_closed.ContainsKey(f.Path)).ToList();

        // Pinned entries keep pin order; the rest stay chronological
        var pinned = _pinnedPaths
            .Select(p => open.FirstOrDefault(f => PathEq(f.Path, p)))
            .Where(f => f is not null)
            .Select(f => f!)
            .ToList();
        // Pinning wins over origin: a pinned team artifact sits in the pinned row and
        // keeps its badge. Row says what kind of tab it is, the badge says whose it is.
        var unpinned = open.Where(f => !IsPinned(f.Path)).ToList();
        var mine = unpinned.Where(f => f.Origin == ArtifactOrigin.Mine).ToList();

        var current = CurrentEntry;
        var selectedPath = current?.Path;
        // A pinned tab shouldn't be yanked away by a newly written artifact — and
        // neither should a team one, which is the whole reason team has its own row:
        // a colleague writing a file must never pull the view off what you're reading.
        // An outside file is the same: you went to it on purpose.
        var onPinned = selectedPath is not null && IsPinned(selectedPath);
        var onOthers = current is not null && current.Origin != ArtifactOrigin.Mine;
        // "Latest" is the newest of your own in the row; a team or outside file sharing
        // a group's row can be newer without being what a new artifact displaces
        var lastOwn = _files.LastOrDefault(f => f.Origin == ArtifactOrigin.Mine);
        var wasAtLatest = selectLatest
            || (!onPinned && !onOthers && (lastOwn is null || selectedPath == lastOwn.Path));

        // Something new or rewritten since the last scan, as opposed to a rescan that
        // merely ran — only that may pull the view into another group.
        var arrived = mine.Count > 0 && mine[^1].LastWrite > _latestWrite;
        if (arrived) _latestWrite = mine[^1].LastWrite;

        // A group view lasts only while it has tabs to show (folder removed, files
        // moved out or all closed): fall back to everything rather than an empty row.
        if (_group != AllGroups && !unpinned.Any(InMainRow)) _group = AllGroups;

        _syncingSelection = true;
        _files.Clear();
        foreach (var f in unpinned.Where(InMainRow)) _files.Add(f);
        _pinnedFiles.Clear();
        foreach (var f in pinned) _pinnedFiles.Add(f);
        _teamFiles.Clear();
        foreach (var f in unpinned.Where(InTeamRow)) _teamFiles.Add(f);
        _syncingSelection = false;
        PinnedStrip.Visibility = _pinnedFiles.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        TeamStrip.Visibility = _teamFiles.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        RebuildGroupBar();
        RebuildSidebar();
        RefreshSearchAfterRescan();

        // Counts every row: everything open could be pinned or shared, leaving _files empty
        var order = NavOrder;
        var allTabs = AllTabs;
        TxtEmpty.Visibility = allTabs.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        Web.Visibility = allTabs.Count == 0 ? Visibility.Collapsed : Visibility.Visible;

        if (allTabs.Count == 0)
        {
            TxtTitle.Text = "Waiting for artifacts…";
            TxtDate.Text = "";
            TxtCounter.Text = "";
            _renderedPath = null;
            UpdateNavButtons();
            return;
        }

        // "Latest" means the newest artifact of your own, falling back to the pinned
        // row, and only then to team — so a folder holding nothing but shared files
        // still shows something rather than an empty pane.
        var newest = _files.LastOrDefault(f => f.Origin == ArtifactOrigin.Mine)
                   ?? (_files.Count > 0 ? _files[^1]
                   : order.Count > 0 ? order[^1]
                   : allTabs[^1]);
        // A new artifact comes on screen whichever group it was written into —
        // SelectEntry switches the view to its group rather than leaving it hidden.
        // Not at startup, which reopens the group you were last in.
        if (arrived && !selectLatest) newest = mine[^1];
        var target = wasAtLatest
            ? newest
            : allTabs.FirstOrDefault(f => PathEq(f.Path, selectedPath ?? "")) ?? newest;

        // Selecting triggers the strip's SelectionChanged → ShowEntry. If the selection
        // is unchanged but the file was rewritten, force a re-render.
        if (!PathEq(CurrentEntry?.Path ?? "", target.Path))
            SelectEntry(target.Path);
        else if (target.LastWrite != _renderedWrite)
            _ = ShowEntry(target);

        if (tagError is not null)
        {
            // Said now, and again by the render this rescan may have just started,
            // which would otherwise overwrite it with the document's date. The full
            // parser message goes to the group/tag command results.
            const string shortError = $"{GroupTags.FileName} doesn't parse — the tags from before are still in use";
            TxtDate.Text = shortError;
            _statusNote = (shortError, DateTime.UtcNow);
        }
        UpdateNavButtons();
    }

    // A message for the header that outranks the date of the render that follows it.
    // Short-lived, so a render much later doesn't resurrect it.
    private (string Text, DateTime At)? _statusNote;

    // ---------- Current-doc state (lets Claude Code "see" what's on screen) ----------

    private void WriteCurrentDocState(string path)
    {
        try
        {
            File.WriteAllText(System.IO.Path.Combine(_appDataDir, "current.txt"), path);
        }
        catch (Exception) { /* non-fatal: "look at current doc" just won't resolve */ }
    }

    private void WriteTabsState()
    {
        try
        {
            var tabs = _scanned.Select(f => new
            {
                name = f.Name,
                path = f.Path,
                lastWrite = f.LastWrite,
                open = !_closed.ContainsKey(f.Path),
                pinned = IsPinned(f.Path),
                // So an assistant reading this can tell whose artifact it is — and be
                // told to leave the team ones alone. "external": outside both folders,
                // here only because it was tagged into a group.
                origin = f.Origin switch
                {
                    ArtifactOrigin.Team => "team",
                    ArtifactOrigin.External => "external",
                    _ => "mine"
                },
                // The folder group (subfolder of the watch folder it lives in); "" when
                // none. Kept as it was for anything already reading it.
                group = f.Group,
                // Every group it's in: folder group first, then tags
                groups = GroupsOf(f),
                // Tagged but not at its path: offline, renamed or deleted
                missing = f.Missing,
                current = string.Equals(f.Path, _renderedPath, StringComparison.OrdinalIgnoreCase)
            });
            File.WriteAllText(System.IO.Path.Combine(_appDataDir, "tabs.json"),
                JsonSerializer.Serialize(tabs, new JsonSerializerOptions { WriteIndented = true }));
        }
        catch (Exception) { /* non-fatal: tab listing just goes stale */ }
    }

    // ---------- Control channel (Claude Code drives the viewer via command.txt) ----------
    // Write "capture [png-path]" | "show <file>" | "scroll-to <heading|#id|line[-line]|text>" |
    // "find <text>" | "pdf [pdf-path]" | "copy [file]" | "share [--move] [file]" | "focus [file]" |
    // "group [name|all|ungrouped]" | "move [--file] [file] | <group>" | "tag [file] | <group>" |
    // "untag [file] | <group>" to
    // %LOCALAPPDATA%\ArtifactViewer\command.txt; the outcome lands in command-result.txt.

    private void StartCommandWatcher()
    {
        var cmdFile = System.IO.Path.Combine(_appDataDir, "command.txt");
        try { File.Delete(cmdFile); } catch (Exception) { /* stale command from a previous run */ }

        _cmdWatcher = new FileSystemWatcher(_appDataDir, "command.txt")
        {
            NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.Size,
            EnableRaisingEvents = true
        };
        FileSystemEventHandler onCmd = (_, _) => Dispatcher.InvokeAsync(() => _ = ProcessCommandFile());
        _cmdWatcher.Created += onCmd;
        _cmdWatcher.Changed += onCmd;
        _cmdWatcher.Renamed += (_, _) => Dispatcher.InvokeAsync(() => _ = ProcessCommandFile());
    }

    /// <summary>Backstop for a command file that can't be deleted — bounded work per event.</summary>
    private const int MaxCommandsPerBatch = 10;

    private async Task ProcessCommandFile()
    {
        if (_processingCommand) return;
        var cmdFile = System.IO.Path.Combine(_appDataDir, "command.txt");
        if (!File.Exists(cmdFile)) return;
        _processingCommand = true;
        try
        {
            // A command written while an earlier one is still processing — easily done,
            // since capture/pdf/scroll-to await for seconds — fires a watcher event that
            // this latch swallows, and nothing would ever revisit the file. Under the
            // documented "write a line, wait, read the result" contract that dropped
            // command is indistinguishable from a hang, so keep going until the file
            // stays gone. Handlers are all dispatched here, so a write landing after the
            // last File.Exists queues a fresh callback that runs once this work item
            // completes — by which point the finally below has cleared the latch.
            for (var n = 0; n < MaxCommandsPerBatch && File.Exists(cmdFile); n++)
            {
                var text = await ReadCommandWithRetry(cmdFile);
                try { File.Delete(cmdFile); } catch (Exception) { /* re-processing is harmless */ }
                if (string.IsNullOrEmpty(text)) continue;

                var space = text.IndexOfAny(new[] { ' ', '\t' });
                var verb = (space < 0 ? text : text[..space]).ToLowerInvariant();
                var arg = space < 0 ? "" : text[(space + 1)..].Trim().Trim('"');

                string status = "ok", detail;
                try
                {
                    detail = verb switch
                    {
                        "capture" => await CmdCapture(arg),
                        "show" => CmdShow(arg),
                        "scroll-to" => await CmdScrollTo(arg),
                        "pdf" => await CmdPdf(arg),
                        "copy" => CmdCopy(arg),
                        "share" => CmdShare(arg),
                        "find" => await CmdFind(arg),
                        "focus" => CmdFocus(arg),
                        "group" => CmdGroup(arg),
                        "move" => CmdMove(arg),
                        "tag" => CmdTag(arg, add: true),
                        "untag" => CmdTag(arg, add: false),
                        _ => throw new InvalidOperationException(
                            $"unknown command '{verb}' (capture | show | scroll-to | find | pdf | copy | share | focus | group | move | tag | untag)")
                    };
                }
                catch (Exception ex)
                {
                    status = "error";
                    detail = ex.Message;
                }

                try
                {
                    File.WriteAllText(System.IO.Path.Combine(_appDataDir, "command-result.txt"),
                        JsonSerializer.Serialize(new { command = text, status, detail, at = DateTime.Now },
                            new JsonSerializerOptions { WriteIndented = true }));
                }
                catch (Exception) { /* caller just won't see the ack */ }
            }
        }
        finally { _processingCommand = false; }
    }

    /// <summary>
    /// Reads the command file, tolerating the moment between a file existing and its
    /// contents arriving.
    /// <para>
    /// The watcher fires on Created as soon as the name appears, and the file is
    /// opened with FileShare.ReadWrite — so a writer that has created but not yet
    /// flushed produces a perfectly successful read of an empty string. Treating that
    /// as "no command" deleted the file and dropped the command silently, which under
    /// the documented write-wait-read contract is indistinguishable from a hang: no
    /// result file ever appears and the caller has no way to tell whether the viewer
    /// is busy or simply ignored it. Intermittent, timing-dependent, and invisible —
    /// which is why it survived this long.
    /// </para>
    /// <see cref="ReadTextWithRetry"/> can't own this rule: it also reads artifacts,
    /// where an empty file is a legitimate answer rather than a race.
    /// </summary>
    private static async Task<string?> ReadCommandWithRetry(string path)
    {
        for (var attempt = 0; attempt < 5; attempt++)
        {
            var text = (await ReadTextWithRetry(path))?.Trim();
            if (!string.IsNullOrEmpty(text)) return text;
            // Genuinely gone (someone else's batch took it) — nothing to wait for
            if (!File.Exists(path)) return null;
            await Task.Delay(60);
        }
        return null;   // existed for ~300ms and stayed empty: not a command
    }

    private async Task<string> CmdCapture(string arg)
    {
        if (!_webReady || _renderedPath is null) throw new InvalidOperationException("nothing rendered yet");
        var output = string.IsNullOrEmpty(arg)
            ? System.IO.Path.Combine(_appDataDir, "capture.png")
            : System.IO.Path.GetFullPath(arg);
        Directory.CreateDirectory(System.IO.Path.GetDirectoryName(output)!);
        using (var stream = new FileStream(output, FileMode.Create, FileAccess.Write))
            await Web.CoreWebView2.CapturePreviewAsync(CoreWebView2CapturePreviewImageFormat.Png, stream);
        return output;
    }

    /// <summary>Raises the window. Optional arg shows that artifact first.</summary>
    private string CmdFocus(string arg)
    {
        var shown = string.IsNullOrEmpty(arg) ? null : CmdShow(arg);

        if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
        Activate();

        if (!IsActive)
        {
            // Windows refuses SetForegroundWindow to a process that doesn't own the
            // foreground; a brief topmost flip is the usual way through it. Restores
            // whatever the 📌 pin was set to rather than clobbering it.
            var pinned = Topmost;
            Topmost = true;
            Topmost = pinned;
            Activate();
        }

        // IsActive can report true while the window still isn't in front, so the
        // caller gets the real answer from the OS rather than WPF's view of it
        var state = IsForeground() ? "focused" : "raised (foreground lock — taskbar flash only)";
        return shown is null ? state : $"{state}: {shown}";
    }

    private async Task<string> CmdPdf(string arg)
    {
        if (!_webReady || _renderedPath is null) throw new InvalidOperationException("nothing rendered yet");
        var entry = _scanned.FirstOrDefault(f =>
            string.Equals(f.Path, _renderedPath, StringComparison.OrdinalIgnoreCase))
            ?? throw new InvalidOperationException("the current artifact is no longer on disk");

        // Unlike the menu, the control channel never prompts — default beside the source
        var output = string.IsNullOrEmpty(arg)
            ? System.IO.Path.ChangeExtension(_renderedPath, ".pdf")
            : arg;
        return await ExportPdf(entry, output) ?? throw new InvalidOperationException("export cancelled");
    }

    /// <summary>
    /// "copy [file]" — clipboard the named artifact (showing it on the way, like focus
    /// does) or the current one. Same rules as the tab menu: source text for text-ish
    /// artifacts, a bitmap for images, an error for anything else.
    /// </summary>
    /// <summary>
    /// "share [--move] [file]" — puts the current artifact, or a named one, into the
    /// team folder. Copies by default; --move is opt-in, because an assistant asked to
    /// share something shouldn't quietly remove it from your own folder. Deliberately
    /// never prompts for a folder: running unattended, it must fail with a message
    /// rather than open a dialog nobody is there to see.
    /// </summary>
    private string CmdShare(string arg)
    {
        var move = false;
        if (arg.StartsWith("--move", StringComparison.OrdinalIgnoreCase))
        {
            move = true;
            arg = arg[6..].Trim().Trim('"');
        }

        var path = string.IsNullOrEmpty(arg)
            ? _renderedPath ?? throw new InvalidOperationException("nothing rendered yet")
            : CmdShow(arg);

        var dst = ShareToTeam(path, move);
        TxtDate.Text = $"{(move ? "moved" : "shared")} → {System.IO.Path.GetFileName(dst)}";
        if (move)
        {
            Rescan(selectLatest: false);
            SelectEntry(dst);
        }
        return dst;
    }

    private string CmdCopy(string arg)
    {
        var path = string.IsNullOrEmpty(arg)
            ? _renderedPath ?? throw new InvalidOperationException("nothing rendered yet")
            : CmdShow(arg);

        var detail = CopyArtifact(path);
        TxtDate.Text = $"{detail} → clipboard";
        return $"{detail}: {path}";
    }

    /// <summary>
    /// "find &lt;text&gt;" — greps every searchable artifact and leaves the results in
    /// the sidebar. Two audiences at once: the caller gets the list back so it can
    /// pick one and `show` it, and the user sees on screen what was found and the
    /// query that found it, instead of only being told about it afterwards.
    /// </summary>
    private async Task<string> CmdFind(string arg)
    {
        if (string.IsNullOrEmpty(arg))
            throw new InvalidOperationException("find needs some text to look for");

        // Driving the real box rather than searching around it: one code path, and
        // what's on screen always explains itself.
        FocusSearch(takeFocus: false);
        SearchBox.Text = arg;                 // raises TextChanged → filter now, search debounced
        SearchBox.CaretIndex = arg.Length;

        if (arg.Length >= Search.MinQueryLength)
        {
            // The caller is already blocked waiting for the result file; making it
            // also wait out a debounce meant for a human's typing would be silly.
            _searchDebounce?.Stop();
            await RunSearchAsync(arg);
        }

        if (_allFiles.Count == 0)
            return arg.Length < Search.MinQueryLength
                ? $"no filename contains '{arg}' (under {Search.MinQueryLength} characters, so file contents weren't searched)"
                : $"nothing matching '{arg}'";

        // Your folder and the team folder can each hold a file of the same name, and a
        // bare name is what `show` resolves — so a colliding one is reported by full
        // path instead. Otherwise the caller picks one and opens the other.
        var ambiguous = _allFiles
            .GroupBy(r => r.Entry.Name, StringComparer.OrdinalIgnoreCase)
            .Where(g => g.Count() > 1)
            .Select(g => g.Key)
            .ToHashSet(StringComparer.OrdinalIgnoreCase);

        string Label(SidebarItem r)
        {
            var id = ambiguous.Contains(r.Entry.Name) ? r.Entry.Path : r.Entry.Name;
            return r.Snippet is null ? id : $"{id}:{r.Line}";
        }

        const int MaxListed = 25;
        var listed = _allFiles.Take(MaxListed).Select(Label);
        var more = _allFiles.Count > MaxListed ? $", +{_allFiles.Count - MaxListed} more" : "";

        // "0 matches inside" reads as "searched and found none" — which is wrong when
        // the query was too short to search with, and an assistant relaying that to
        // the user would be reporting a fact the viewer never established.
        var scope = arg.Length < Search.MinQueryLength
            ? $"matched by name only (under {Search.MinQueryLength} characters, so file contents weren't searched)"
            : $"{_hits.Sum(h => h.Count)} match{(_hits.Sum(h => h.Count) == 1 ? "" : "es")} inside";

        return $"{_allFiles.Count} file{(_allFiles.Count == 1 ? "" : "s")}, {scope}: {string.Join(", ", listed)}{more}";
    }

    /// <summary>
    /// Finds the artifact a command names: a full path, "group/file" relative to the
    /// watch folder, or a bare filename. A bare name means the watch folder itself
    /// first, then the newest of your own artifacts by that name in any group, then
    /// the team folder.
    /// </summary>
    private FileEntry ResolveArtifact(string arg)
    {
        FileEntry? ByPath(string path) => _scanned.FirstOrDefault(f => PathEq(f.Path, path));
        bool Named(FileEntry f) => string.Equals(f.Name, arg, StringComparison.OrdinalIgnoreCase);

        FileEntry? entry = null;
        try
        {
            entry = ByPath(System.IO.Path.GetFullPath(arg, _watchDir));
            // A relative path used to resolve against the process's working folder
            if (arg.Contains('\\') || arg.Contains('/')) entry ??= ByPath(System.IO.Path.GetFullPath(arg));
        }
        catch (Exception) { /* not a usable path — it may still be a name */ }

        return entry
            ?? _scanned.LastOrDefault(f => Named(f) && f.Origin == ArtifactOrigin.Mine)
            ?? _scanned.FirstOrDefault(Named)
            ?? throw new InvalidOperationException($"no artifact named '{arg}' in {_watchDir}");
    }

    private string CmdShow(string arg)
    {
        if (string.IsNullOrEmpty(arg)) throw new InvalidOperationException("show needs a file name");
        var entry = ResolveArtifact(arg);

        if (_closed.Remove(entry.Path))
        {
            SaveClosed();
            Reopen(entry);
        }
        SelectEntry(entry.Path);
        return entry.Path;
    }

    /// <summary>
    /// "group [name|all|ungrouped]" — switches the tab row to one group. With no
    /// argument it changes nothing and reports the current group and the others.
    /// </summary>
    private string CmdGroup(string arg)
    {
        var chips = GroupChips();
        string Describe(GroupChip c) => $"{c.Label.ToLowerInvariant()} ({c.Count})";

        if (string.IsNullOrEmpty(arg))
            return $"current: {Describe(chips.FirstOrDefault(c => SameGroup(c.Key, _group)) ?? chips[0])}; groups: {string.Join(", ", chips.Select(Describe))}"
                + (_tagStore.LoadError is { } err ? $" — {err}" : "");

        var chip = chips.FirstOrDefault(c => string.Equals(c.Label, arg, StringComparison.OrdinalIgnoreCase))
            ?? throw new InvalidOperationException(
                $"no group named '{arg}' with open tabs (groups: {string.Join(", ", chips.Select(Describe))})");
        ShowGroup(chip.Key);
        return Describe(chip);
    }

    /// <summary>
    /// "move [file] | &lt;group&gt;" — puts an artifact (the current one when none is
    /// named) in exactly that group by tagging it, leaving any other tagged groups.
    /// The file doesn't move, so links to it keep working; a folder group it has
    /// stays, since only moving the file changes that. "ungrouped" clears its tags.
    /// <para>
    /// "move --file [file] | &lt;group&gt;" is the physical move into the group's
    /// subfolder (or back to the watch folder for "ungrouped"), as before tags.
    /// </para>
    /// </summary>
    private string CmdMove(string arg)
    {
        var physical = false;
        if (arg.StartsWith("--file", StringComparison.OrdinalIgnoreCase)
            && (arg.Length == 6 || arg[6] is ' ' or '\t' or '|'))
        {
            physical = true;
            arg = arg[6..].Trim();
        }
        var (entry, group) = ParseFileAndGroup(arg, physical ? "move --file" : "move");
        return physical ? MoveToGroup(entry, group) : TagMove(entry, group);
    }

    /// <summary>"tag [file] | &lt;group&gt;" adds a group, keeping the others; "untag" removes one.</summary>
    private string CmdTag(string arg, bool add)
    {
        var (entry, group) = ParseFileAndGroup(arg, add ? "tag" : "untag");
        return add ? AddTag(entry, group) : RemoveTag(entry, group);
    }

    /// <summary>Splits "[file] | group" on the last bar; no file means the one on screen.</summary>
    private (FileEntry Entry, string Group) ParseFileAndGroup(string arg, string verb)
    {
        var bar = arg.LastIndexOf('|');
        if (bar < 0) throw new InvalidOperationException($"{verb} needs a group: {verb} [file] | <group>");
        var file = arg[..bar].Trim().Trim('"');
        var group = arg[(bar + 1)..].Trim().Trim('"');

        var entry = file.Length > 0
            ? ResolveForTagging(file)
            : _scanned.FirstOrDefault(f => PathEq(f.Path, _renderedPath ?? ""))
              ?? throw new InvalidOperationException("nothing rendered yet");
        return (entry, group);
    }

    /// <summary>
    /// Like <see cref="ResolveArtifact"/>, plus any file the viewer can render given by
    /// path — anywhere on disk, since tagging is how an outside file gets in.
    /// </summary>
    private FileEntry ResolveForTagging(string arg)
    {
        try { return ResolveArtifact(arg); }
        catch (InvalidOperationException) when (arg.Contains('\\') || arg.Contains('/') || System.IO.Path.IsPathRooted(arg))
        {
            string full;
            try
            {
                full = System.IO.Path.IsPathRooted(arg)
                    ? System.IO.Path.GetFullPath(arg)
                    : System.IO.Path.GetFullPath(arg, _watchDir);
            }
            catch (Exception) { throw new InvalidOperationException($"'{arg}' isn't a usable path"); }

            if (!File.Exists(full)) throw new InvalidOperationException($"no file at {full}");
            var ext = System.IO.Path.GetExtension(full).ToLowerInvariant();
            if (!SupportedExtensions.Contains(ext))
                throw new InvalidOperationException($"the viewer can't render {(ext.Length == 0 ? "files without an extension" : ext + " files")}: {full}");
            return new FileEntry(full, System.IO.Path.GetFileName(full), File.GetLastWriteTime(full),
                                 OriginOf(full), FolderGroupOf(full));
        }
    }

    /// <summary>
    /// Page-side text helpers, shared by <c>scroll-to</c> and find-next. Flattens the
    /// rendered text into one string while remembering which node covers which span,
    /// and turns an offset span back into a DOM Range.
    ///
    /// One copy on purpose: two walkers that agree today and drift later is the bug
    /// nobody finds, because both features keep working — they just stop landing on
    /// the same place.
    /// </summary>
    private const string TextMapJs = """
// Block boundaries become synthetic newlines so text can't false-match across
// blocks, and "the line containing the match" means the block.
const BLOCK = /^(ADDRESS|ARTICLE|ASIDE|BLOCKQUOTE|BR|DD|DETAILS|DIV|DL|DT|FIGCAPTION|FIGURE|FOOTER|H[1-6]|HEADER|HR|LI|MAIN|NAV|OL|P|PRE|SECTION|SUMMARY|TABLE|TD|TH|TR|UL)$/;
const mapText = root => {
  const t = { nodes: [], full: '' };
  const walk = node => {
    for (const c of node.childNodes) {
      if (c.nodeType === Node.TEXT_NODE) {
        t.nodes.push({ n: c, start: t.full.length });
        t.full += c.nodeValue;
      // #idx is the SQL jump index and the markdown outline — navigation chrome
      // that repeats every heading in the document. Walking it would make the
      // first hit for any heading phrase land in the sidebar rather than the
      // text, and would double the match count for anything named in a heading.
      } else if (c.nodeType === Node.ELEMENT_NODE && c.id !== 'idx' &&
                 !/^(SCRIPT|STYLE|NOSCRIPT)$/.test(c.tagName)) {
        walk(c);
        if (BLOCK.test(c.tagName) && !t.full.endsWith('\n')) t.full += '\n';
      }
    }
  };
  walk(root);
  return t;
};
const rangeFor = (t, s, e) => {
  const r = document.createRange();
  let startSet = false;
  for (const { n, start } of t.nodes) {
    const end = start + n.nodeValue.length;
    if (!startSet) {
      if (end <= s) continue;
      r.setStart(n, Math.max(0, s - start));
      startSet = true;
    }
    if (start >= e) break;
    r.setEnd(n, Math.min(n.nodeValue.length, Math.max(0, e - start)));
  }
  return startSet ? r : null;
};
""";

    private async Task<string> CmdScrollTo(string arg)
    {
        if (string.IsNullOrEmpty(arg)) throw new InvalidOperationException("scroll-to needs a heading, #anchor, line number, or text to find");
        if (!_webReady || _renderedPath is null) throw new InvalidOperationException("nothing rendered yet");
        var query = JsonSerializer.Serialize(arg.TrimStart('#'));
        var result = await Web.CoreWebView2.ExecuteScriptAsync($$"""
            (() => {
              const raw = {{query}};
              const q = raw.toLowerCase();
              const FLASH_MS = 2600, FADE_MS = 1300;

              if (!document.getElementById('av-scroll-style')) {
                const st = document.createElement('style');
                st.id = 'av-scroll-style';
                st.textContent =
                  '::highlight(av-scroll) { background-color: rgba(232,179,57,.32); }' +
                  '.av-flash { outline: 2px solid rgba(232,179,57,.9); outline-offset: 3px; border-radius: 3px; transition: outline-color 1.2s ease; }' +
                  '.av-flash-fade { outline-color: transparent; }';
                document.head.appendChild(st);
              }
              const flashEl = el => {
                el.classList.add('av-flash');
                setTimeout(() => el.classList.add('av-flash-fade'), FLASH_MS);
                setTimeout(() => el.classList.remove('av-flash', 'av-flash-fade'), FLASH_MS + FADE_MS);
              };
              const flashRange = r => {
                // Custom Highlight API paints the range without touching the DOM;
                // if this Chromium somehow lacks it, flash the containing element instead.
                if (window.Highlight && CSS.highlights) {
                  CSS.highlights.set('av-scroll', new Highlight(r));
                  setTimeout(() => CSS.highlights.delete('av-scroll'), FLASH_MS + FADE_MS);
                } else if (r.startContainer.parentElement) {
                  flashEl(r.startContainer.parentElement);
                }
              };

              // 1+2: anchor id, then heading substring — the original contract
              const all = [...document.querySelectorAll('h1,h2,h3,h4,h5,h6,[id]')];
              let el = all.find(e => (e.id || '').toLowerCase() === q);
              let kind = el ? 'anchor' : '';
              if (!el) {
                el = all.find(e => /^H[1-6]$/.test(e.tagName) && e.textContent.trim().toLowerCase().includes(q));
                kind = el ? 'heading' : '';
              }
              if (el) {
                el.scrollIntoView({ behavior: 'smooth', block: 'start' });
                flashEl(el);
                return kind;
              }

              // Flatten rendered text, remembering which node covers which span
              {{TextMapJs}}
              const goTo = r => {
                // Not scrollIntoView: the range's parent element can be the whole
                // <code> block, which would scroll to the top of the file.
                const rect = r.getBoundingClientRect();
                window.scrollTo({ top: window.scrollY + rect.top - Math.max(60, window.innerHeight / 3), behavior: 'smooth' });
                flashRange(r);
              };

              // 3: "355" or "355-367" on a code/log artifact = source line numbers.
              // Line offsets come from the code element's own subtree — the body has
              // stray whitespace nodes around <pre> that would shift every line by one.
              const m = raw.trim().match(/^(\d+)(?:\s*-\s*(\d+))?$/);
              const codes = document.querySelectorAll('body > pre > code');
              if (m && codes.length === 1) {
                let a = +m[1], b = m[2] ? +m[2] : a;
                if (a > b) { const sw = a; a = b; b = sw; }
                const ct = mapText(codes[0]);
                const starts = [0];
                for (let i = 0; i < ct.full.length; i++) if (ct.full.charCodeAt(i) === 10) starts.push(i + 1);
                if (a <= starts.length) {
                  const s = starts[a - 1];
                  const e = b < starts.length ? starts[b] - 1 : ct.full.length;
                  const r = rangeFor(ct, s, Math.max(e, s + 1));
                  if (r) { goTo(r); return 'lines'; }
                }
              }

              // 4: plain text — first case-insensitive match, highlight its whole line/block
              const bt = mapText(document.body);
              const idx = bt.full.toLowerCase().indexOf(q);
              if (idx >= 0) {
                const ls = bt.full.lastIndexOf('\n', idx) + 1;
                let le = bt.full.indexOf('\n', idx + q.length);
                if (le < 0) le = bt.full.length;
                const r = rangeFor(bt, ls, le);
                if (r) { goTo(r); return 'text'; }
              }
              return 'not-found';
            })()
            """);
        return result.Trim('"') switch
        {
            "anchor" => $"scrolled to anchor '{arg}'",
            "heading" => $"scrolled to heading '{arg}'",
            "lines" => $"scrolled to line(s) {arg}",
            "text" => $"scrolled to first match of '{arg}'",
            _ => throw new InvalidOperationException($"nothing matching '{arg}' — no heading, anchor, line number, or text hit")
        };
    }

    // ---------- PDF export ----------
    // Prints the live render through the page's @media print rules. No external
    // tooling: WebView2 already is the Chromium that would otherwise be shelled out to.

    /// <summary>Waits for the current artifact to finish rendering before it's printed.</summary>
    private async Task WaitForRenderAsync()
    {
        var primary = _expectRenderSignal ? _renderSignal : _navSignal;
        if (primary is not null)
        {
            // CDN-backed renderers (mermaid, docx-preview) can be slow or, offline,
            // never finish. Printing a partial page beats hanging on the export.
            var budget = TimeSpan.FromSeconds(_expectRenderSignal ? 12 : 5);
            await Task.WhenAny(primary.Task, Task.Delay(budget));
        }
        await Task.Delay(150); // let layout settle after the last script mutation
    }

    /// <summary>
    /// Exports an artifact to PDF. <paramref name="outputPath"/> null prompts for a
    /// destination; the control channel passes one. Returns null if cancelled.
    /// </summary>
    private async Task<string?> ExportPdf(FileEntry entry, string? outputPath)
    {
        if (!_webReady) throw new InvalidOperationException("viewer not ready yet");

        var ext = System.IO.Path.GetExtension(entry.Path).ToLowerInvariant();
        if (NonPrintableExtensions.Contains(ext))
            throw new InvalidOperationException($"{ext} artifacts can't be exported to PDF");

        // PrintToPdfAsync prints what's on screen, so the tab has to be showing
        if (!string.Equals(_renderedPath, entry.Path, StringComparison.OrdinalIgnoreCase))
        {
            if (!NavOrder.Any(f => PathEq(f.Path, entry.Path)))
                throw new InvalidOperationException($"'{entry.Name}' has no open tab to render");
            SelectEntry(entry.Path);
        }
        await WaitForRenderAsync();

        string output;
        if (outputPath is null)
        {
            var dlg = new Microsoft.Win32.SaveFileDialog
            {
                Title = "Export to PDF",
                FileName = System.IO.Path.GetFileNameWithoutExtension(entry.Name) + ".pdf",
                DefaultExt = ".pdf",
                Filter = "PDF document (*.pdf)|*.pdf",
                // Defaults into the watch folder so the export lands as its own artifact
                InitialDirectory = _watchDir,
                OverwritePrompt = true
            };
            if (dlg.ShowDialog(this) != true) return null;
            output = dlg.FileName;
        }
        else
        {
            output = System.IO.Path.GetFullPath(outputPath);
            if (!output.EndsWith(".pdf", StringComparison.OrdinalIgnoreCase)) output += ".pdf";
        }
        Directory.CreateDirectory(System.IO.Path.GetDirectoryName(output)!);

        var settings = Web.CoreWebView2.Environment.CreatePrintSettings();
        settings.ShouldPrintBackgrounds = true;  // table shading, code blocks, mermaid fills
        settings.ShouldPrintHeaderAndFooter = true;
        settings.HeaderTitle = entry.Name;
        settings.FooterUri = "";                 // the render.viewer URL is noise; date + page number remain
        settings.MarginTop = settings.MarginBottom = 0.5;
        settings.MarginLeft = settings.MarginRight = 0.55;

        if (!await Web.CoreWebView2.PrintToPdfAsync(output, settings))
            throw new InvalidOperationException("the print job failed");
        return output;
    }

    private async void TabExportPdf_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.DataContext is not FileEntry entry) return;
        try
        {
            var output = await ExportPdf(entry, null);
            if (output is not null) TxtDate.Text = $"exported → {System.IO.Path.GetFileName(output)}";
        }
        catch (Exception ex)
        {
            TxtDate.Text = $"export failed: {ex.Message}";
        }
    }

    // ---------- Copy to clipboard ----------

    private static bool CanCopyText(string path) =>
        TextCopyExtensions.Contains(System.IO.Path.GetExtension(path).ToLowerInvariant());

    private static bool CanCopyImage(string path) =>
        ImageCopyExtensions.Contains(System.IO.Path.GetExtension(path).ToLowerInvariant());

    /// <summary>
    /// WPF's Clipboard has no retrying overload (that one is WinForms), and the single-shot
    /// call throws CLIPBRD_E_CANT_OPEN whenever another process has the clipboard open.
    /// </summary>
    private static void SetClipboard(object payload)
    {
        for (var attempt = 1; ; attempt++)
        {
            try { Clipboard.SetDataObject(payload, true); return; }
            catch (System.Runtime.InteropServices.COMException) when (attempt < 5)
            {
                System.Threading.Thread.Sleep(100);
            }
        }
    }

    /// <summary>
    /// Puts an artifact on the clipboard and describes what landed there. Shared by the
    /// tab menu and the control channel's "copy" so both behave identically.
    /// </summary>
    private static string CopyArtifact(string path)
    {
        if (!File.Exists(path)) throw new InvalidOperationException("the artifact is no longer on disk");

        if (CanCopyText(path))
        {
            var text = File.ReadAllText(path);
            SetClipboard(text);
            var lines = text.Length == 0 ? 0 : text.Count(c => c == '\n') + 1;
            return $"copied {lines:N0} lines";
        }

        if (CanCopyImage(path))
        {
            var image = new BitmapImage();
            image.BeginInit();
            image.CacheOption = BitmapCacheOption.OnLoad;   // don't hold the file open
            image.UriSource = new Uri(path);
            image.EndInit();
            SetClipboard(image);
            return "copied image";
        }

        throw new InvalidOperationException(
            $"nothing to copy from a {System.IO.Path.GetExtension(path)} artifact");
    }

    private void TabCopy_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if ((sender as FrameworkElement)?.DataContext is not FileEntry entry) return;
        try { TxtDate.Text = $"{CopyArtifact(entry.Path)} → clipboard"; }
        catch (Exception ex) { TxtDate.Text = $"copy failed: {ex.Message}"; }
    }

    // ---------- Reveal in Explorer ----------

    /// <summary>
    /// Opens Explorer with the artifact selected. The path is passed after the
    /// /select, switch inside quotes because artifact paths routinely contain
    /// spaces (Documents\claude_artifacts, the Dropbox team folder), and Explorer
    /// treats an unquoted space as an argument break.
    /// </summary>
    private void TabReveal_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if ((sender as FrameworkElement)?.DataContext is not FileEntry entry) return;

        try
        {
            if (File.Exists(entry.Path))
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{entry.Path}\""));
            }
            else
            {
                // The tab can outlive the file (deleted or moved under the watcher).
                // Fall back to the containing folder rather than doing nothing —
                // explorer.exe /select, on a missing file opens Documents instead.
                var dir = System.IO.Path.GetDirectoryName(entry.Path);
                if (dir is null || !Directory.Exists(dir))
                {
                    TxtDate.Text = "file and folder are both gone";
                    return;
                }
                Process.Start(new ProcessStartInfo("explorer.exe", $"\"{dir}\""));
                TxtDate.Text = "file is gone — opened its folder";
            }
        }
        catch (Exception ex)
        {
            TxtDate.Text = $"reveal failed: {ex.Message}";
        }
    }

    // ---------- Keep (promote to a durable folder) ----------

    private bool PickKeepDir()
    {
        var dlg = new Microsoft.Win32.OpenFolderDialog { Title = "Choose your keep folder (where kept artifacts are copied)" };
        if (dlg.ShowDialog(this) != true) return false;
        SaveSetting("keepDir", dlg.FolderName);
        return true;
    }

    private void BtnKeep_Click(object sender, RoutedEventArgs e)
    {
        if (_renderedPath is null || !File.Exists(_renderedPath)) return;
        var keepDir = LoadSetting("keepDir");
        if (keepDir is null || !Directory.Exists(keepDir))
        {
            if (!PickKeepDir()) return;
            keepDir = LoadSetting("keepDir")!;
        }

        // Never overwrite in the keep folder — it's a store, not a scratchpad
        var name = System.IO.Path.GetFileNameWithoutExtension(_renderedPath);
        var ext = System.IO.Path.GetExtension(_renderedPath);
        var dst = System.IO.Path.Combine(keepDir, name + ext);
        for (var n = 2; File.Exists(dst); n++)
            dst = System.IO.Path.Combine(keepDir, $"{name} ({n}){ext}");

        try
        {
            File.Copy(_renderedPath, dst);
            TxtDate.Text = $"kept → {System.IO.Path.GetFileName(dst)}";
        }
        catch (Exception ex)
        {
            TxtDate.Text = $"keep failed: {ex.Message}";
        }
    }

    private void BtnKeep_RightClick(object sender, MouseButtonEventArgs e) => PickKeepDir();

    // ---------- Team folder ----------
    // A second, opt-in watch folder shared with colleagues — a synced folder both
    // machines already have, so there's no server, no port and no discovery here.
    // Unset by default, and while unset the app behaves exactly as it did before it.

    /// <summary>Greys the button until a team folder exists, and names it in the tooltip.</summary>
    private void UpdateTeamButton()
    {
        var set = _teamDir is not null;
        BtnTeam.Opacity = set ? 1.0 : 0.4;
        BtnTeam.ToolTip = set
            ? $"Team folder: {_teamDir}\nClick to open · right-click to change or clear"
            : "Team folder (not set) — click to choose a shared folder to watch alongside yours";

        // Nothing to share into until there's a team folder, so the button isn't there
        BtnShare.Visibility = set ? Visibility.Visible : Visibility.Collapsed;

        // Team artifacts are served from their own origin; without this a team PDF,
        // image or HTML resolves against the watch folder and 404s.
        if (_webReady)
        {
            try
            {
                Web.CoreWebView2.ClearVirtualHostNameToFolderMapping(Renderers.TeamHost);
                if (set)
                    Web.CoreWebView2.SetVirtualHostNameToFolderMapping(
                        Renderers.TeamHost, _teamDir!, CoreWebView2HostResourceAccessKind.Allow);
            }
            catch (Exception) { /* nothing mapped yet: Clear on an absent host throws */ }
        }
    }

    private bool PickTeamDir()
    {
        var dlg = new Microsoft.Win32.OpenFolderDialog
        {
            Title = "Choose a shared team folder to watch alongside your own"
        };
        if (dlg.ShowDialog(this) != true) return false;

        // Watching your own folder twice would double every tab
        if (PathEq(dlg.FolderName, _watchDir.TrimEnd('\\')))
        {
            MessageBox.Show(this,
                "That's the folder already being watched. Pick a different one to share with your team.",
                "Team folder", MessageBoxButton.OK, MessageBoxImage.Information);
            return false;
        }

        SetTeamDir(dlg.FolderName);
        return true;
    }

    private void SetTeamDir(string? dir)
    {
        _teamDir = dir;
        SaveSetting("teamDir", dir ?? "");
        StartTeamWatcher();
        UpdateTeamButton();
        Rescan(selectLatest: false);
    }

    private void BtnTeam_Click(object sender, RoutedEventArgs e)
    {
        if (_teamDir is null || !Directory.Exists(_teamDir)) { PickTeamDir(); return; }
        try { Process.Start(new ProcessStartInfo(_teamDir) { UseShellExecute = true }); }
        catch (Exception) { /* the folder went away; the next rescan notices */ }
    }

    private void BtnTeam_RightClick(object sender, MouseButtonEventArgs e)
    {
        if (_teamDir is null) { PickTeamDir(); return; }

        var answer = MessageBox.Show(this,
            $"Team folder is:\n{_teamDir}\n\nYes — choose a different folder\nNo — stop watching it\nCancel — leave it alone",
            "Team folder", MessageBoxButton.YesNoCancel, MessageBoxImage.Question);

        if (answer == MessageBoxResult.Yes) PickTeamDir();
        // Clearing only stops watching. Nothing on disk is touched, and the closed
        // and pinned state of those artifacts survives for if it's set again.
        else if (answer == MessageBoxResult.No) SetTeamDir(null);
    }

    /// <summary>
    /// Copies an artifact into the team folder — the outbound half of sharing, and
    /// the twin of Keep. Overwrites by name, matching drag &amp; drop: sharing a
    /// revised version of the same deliverable is the common case, and a synced
    /// folder makes its own conflicted copy if two people write at once.
    /// </summary>
    private string ShareToTeam(string sourcePath, bool move = false)
    {
        if (_teamDir is null) throw new InvalidOperationException(
            "no team folder set — click the team folder button in the toolbar to choose one");
        if (!Directory.Exists(_teamDir)) throw new InvalidOperationException(
            $"team folder is unreachable: {_teamDir}");
        if (PathEq(System.IO.Path.GetDirectoryName(sourcePath) ?? "", _teamDir.TrimEnd('\\')))
            throw new InvalidOperationException("that artifact is already in the team folder");

        var dst = System.IO.Path.Combine(_teamDir, System.IO.Path.GetFileName(sourcePath));
        if (move) File.Move(sourcePath, dst, overwrite: true);
        else File.Copy(sourcePath, dst, overwrite: true);
        return dst;
    }

    /// <summary>
    /// Left-click copies, right-click moves. Copy is the default because the watch
    /// folder is where your own history lives and sharing shouldn't empty it; move is
    /// there for the handoff case, where the artifact was only ever for them.
    /// </summary>
    private void BtnShare_Click(object sender, RoutedEventArgs e) => Share(move: false);

    private void BtnShare_RightClick(object sender, MouseButtonEventArgs e) => Share(move: true);

    private void Share(bool move)
    {
        if (_renderedPath is null || !File.Exists(_renderedPath)) return;
        if (_teamDir is null && !PickTeamDir()) return;

        try
        {
            var dst = ShareToTeam(_renderedPath, move);
            TxtDate.Text = $"{(move ? "moved" : "shared")} → {System.IO.Path.GetFileName(dst)}";
            // Only a move needs following: it leaves the old path dead, so the
            // selection has to land on the team copy. A copy leaves you on your own
            // artifact, which is where you were working.
            if (move)
            {
                Rescan(selectLatest: false);
                SelectEntry(dst);
            }
        }
        catch (Exception ex) { TxtDate.Text = $"share failed: {ex.Message}"; }
    }

    // ---------- Drag & drop ----------

    private void Window_DragOver(object sender, DragEventArgs e)
    {
        e.Effects = e.Data.GetDataPresent(DataFormats.FileDrop)
            ? DragDropEffects.Copy
            : DragDropEffects.None;
        e.Handled = true;
    }

    private void Window_Drop(object sender, DragEventArgs e)
    {
        if (e.Data.GetData(DataFormats.FileDrop) is string[] dropped) ImportFiles(dropped);
    }

    private void Web_WebMessageReceived(object? sender, CoreWebView2WebMessageReceivedEventArgs e)
    {
        string message;
        try { message = e.TryGetWebMessageAsString(); }
        catch (Exception) { return; } // non-string message from page content

        if (message == "render-done")
        {
            _renderSignal?.TrySetResult(true);
            return;
        }
        if (message != "files-dropped") return;

        var paths = e.AdditionalObjects?.OfType<CoreWebView2File>().Select(f => f.Path).ToArray();
        if (paths is { Length: > 0 }) ImportFiles(paths);
    }

    private void ImportFiles(string[] dropped)
    {
        string? lastAdded = null;
        foreach (var src in dropped)
        {
            if (!File.Exists(src)) continue; // skips directories too
            if (!SupportedExtensions.Contains(System.IO.Path.GetExtension(src).ToLowerInvariant())) continue;

            var dst = System.IO.Path.Combine(_watchDir, System.IO.Path.GetFileName(src));
            if (string.Equals(System.IO.Path.GetFullPath(src), System.IO.Path.GetFullPath(dst),
                    StringComparison.OrdinalIgnoreCase))
            {
                lastAdded = dst; // already in the watch folder — just show it
                continue;
            }

            try
            {
                File.Copy(src, dst, overwrite: true);
                // Copy preserves the source timestamp; bump it so the file sorts newest
                File.SetLastWriteTime(dst, DateTime.Now);
                lastAdded = dst;
            }
            catch (Exception) { /* locked/unreadable source — skip it */ }
        }

        if (lastAdded is null) return;
        Rescan(selectLatest: false);
        SelectEntry(lastAdded);
    }

    // ---------- Navigation ----------

    private bool _syncingSelection;

    private void RebuildSidebar()
    {
        _syncingSelection = true;
        var selectedPath = (TabStrip.SelectedItem as FileEntry)?.Path;
        _allFiles.Clear();
        foreach (var item in VisibleSidebarItems()) _allFiles.Add(item);
        if (selectedPath is not null)
            SideList.SelectedItem = _allFiles.FirstOrDefault(s => s.Entry.Path == selectedPath);
        _syncingSelection = false;
        WriteTabsState();
    }

    /// <summary>
    /// The sidebar's rows for the current query — every artifact when there isn't
    /// one. Name matches lead, then files that only matched on their contents:
    /// remembering the name is a stronger signal than remembering a phrase, and
    /// when you have both you want the named one first. Within each group the list
    /// stays chronological, because that is what the sidebar *is*.
    /// </summary>
    private IEnumerable<SidebarItem> VisibleSidebarItems()
    {
        if (_query.Length == 0)
            return _scanned.Select(f => new SidebarItem(f, _closed.ContainsKey(f.Path)));

        var hits = new Dictionary<string, SearchHit>(StringComparer.OrdinalIgnoreCase);
        foreach (var hit in _hits) hits[hit.Path] = hit;

        SidebarItem? Row(FileEntry f)
        {
            var named = f.Name.Contains(_query, StringComparison.OrdinalIgnoreCase);
            var inside = hits.TryGetValue(f.Path, out var hit);
            if (!named && !inside) return null;
            var closed = _closed.ContainsKey(f.Path);
            // A named match that also matched inside still shows its snippet — the
            // extra line costs nothing and answers "is this the one?" without a click.
            return inside
                ? new SidebarItem(f, closed, hit!.Snippet, hit.Line, hit.Count)
                : new SidebarItem(f, closed);
        }

        var rows = _scanned.Select(Row).Where(r => r is not null).Select(r => r!).ToList();
        return rows.Where(r => r.Entry.Name.Contains(_query, StringComparison.OrdinalIgnoreCase))
            .Concat(rows.Where(r => !r.Entry.Name.Contains(_query, StringComparison.OrdinalIgnoreCase)));
    }

    // ---------- Sidebar filter / folder search ----------
    // The filename half is instant and free. The content half reads files, so it
    // waits for a pause in typing, runs off the UI thread, and is abandoned the
    // moment the next keystroke arrives.

    private const int SearchDebounceMs = 300;

    private void SearchBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        var query = SearchBox.Text.Trim();
        if (string.Equals(query, _query, StringComparison.Ordinal)) return;
        _query = query;

        // Whatever the last query found is wrong for this one, and showing stale
        // hits under a changed query is worse than showing none.
        _searchCts?.Cancel();
        _hits = new List<SearchHit>();
        _searchRunning = false;
        _searchDebounce?.Stop();

        RebuildSidebar();
        UpdateSearchStatus();

        // An emptied box shouldn't leave the open document still marked up
        if (_query.Length == 0) _ = ClearFindHighlights();

        if (_query.Length < Search.MinQueryLength) return;
        QueueSearch();
    }

    /// <summary>Starts (or restarts) the debounce that runs the content search.</summary>
    private void QueueSearch()
    {
        if (_searchDebounce is null)
        {
            _searchDebounce = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(SearchDebounceMs) };
            // Reads _query at fire time rather than capturing, so the timer is built
            // once and always searches for whatever is in the box now.
            _searchDebounce.Tick += (_, _) => { _searchDebounce!.Stop(); _ = RunSearchAsync(_query); };
        }
        _searchDebounce.Stop();
        _searchDebounce.Start();
    }

    /// <summary>
    /// Re-runs the active search after the folder changed underneath it. Without
    /// this, an artifact written while a search is on screen appears in the list as
    /// a filename match only — never searched, no snippet — and the count under the
    /// box describes the previous contents of the folder. Which is exactly the case
    /// this app is built around: Claude writing files while you are looking.
    /// </summary>
    private void RefreshSearchAfterRescan()
    {
        if (_query.Length == 0) return;

        if (_query.Length >= Search.MinQueryLength)
        {
            // Debounced rather than immediate: a rescan is already the tail of a burst
            // of file events, and re-grepping the folder per event would be wasteful.
            // The previous hits stay on screen meanwhile, marked as being re-checked —
            // stale-but-labelled beats a list that empties and refills under the cursor.
            _searchRunning = true;
            QueueSearch();
        }
        UpdateSearchStatus();
    }

    /// <summary>
    /// Greps every searchable artifact for <paramref name="query"/> off the UI thread.
    /// Results are discarded unless they're still the answer to what's in the box —
    /// a slow search that finishes after the user has typed on has nothing to say.
    /// </summary>
    private async Task RunSearchAsync(string query)
    {
        if (query.Length < Search.MinQueryLength) return;

        // Cancelled but not disposed: a worker thread is still holding the old token,
        // and disposing under it turns a cancellation into an ObjectDisposedException.
        // These carry no timer or registration, so letting the GC take them is fine.
        _searchCts?.Cancel();
        var cts = new CancellationTokenSource();
        _searchCts = cts;
        var ct = cts.Token;

        var candidates = _scanned
            .Where(f => !f.Missing)
            .Where(f => SearchableExtensions.Contains(System.IO.Path.GetExtension(f.Path).ToLowerInvariant()))
            .Select(f => f.Path)
            .ToList();

        _searchRunning = true;
        UpdateSearchStatus();

        List<SearchHit> found;
        try
        {
            found = await Task.Run(() =>
            {
                var results = new List<SearchHit>();
                foreach (var path in candidates)
                {
                    ct.ThrowIfCancellationRequested();
                    if (Search.InFile(path, query, ct) is { } hit) results.Add(hit);
                }
                return results;
            }, ct);
        }
        catch (OperationCanceledException)
        {
            // A newer search owns the box now, and it will set the status itself
            return;
        }

        // The box moved on while this ran — say nothing rather than contradict it
        if (!string.Equals(query, _query, StringComparison.Ordinal)) return;

        _hits = found;
        _searchRunning = false;
        RebuildSidebar();
        UpdateSearchStatus();
    }

    /// <summary>
    /// The line under the box. It exists for the empty result: without it, a query
    /// that matched nothing and a query still being searched look identical.
    /// </summary>
    private void UpdateSearchStatus()
    {
        if (_query.Length == 0)
        {
            TxtSearchStatus.Visibility = Visibility.Collapsed;
            return;
        }
        TxtSearchStatus.Visibility = Visibility.Visible;

        var shown = _allFiles.Count;
        var files = shown == 1 ? "file" : "files";

        if (_query.Length < Search.MinQueryLength)
        {
            TxtSearchStatus.Text = shown == 0
                ? $"no filename match · {Search.MinQueryLength} letters to search inside"
                : $"{shown} {files} by name · {Search.MinQueryLength} letters to search inside";
            return;
        }

        if (_searchRunning)
        {
            TxtSearchStatus.Text = $"{shown} by name · looking inside files…";
            return;
        }

        if (shown == 0)
        {
            TxtSearchStatus.Text = "nothing found";
            return;
        }

        var inside = _hits.Sum(h => h.Count);
        TxtSearchStatus.Text = inside == 0
            ? $"{shown} {files} by name"
            : $"{shown} {files} · {inside} match{(inside == 1 ? "" : "es")} inside";
    }

    private void SearchClear_Click(object sender, RoutedEventArgs e) => ClearSearch();

    private void ClearSearch()
    {
        SearchBox.Clear();          // raises TextChanged, which does the rest
        SearchBox.Focus();
    }

    /// <summary>
    /// Reveals the search box, showing the sidebar if it's hidden. Ctrl+Shift+F takes
    /// the keyboard with it; the <c>find</c> command doesn't — an assistant putting
    /// results on screen shouldn't pull the caret out of whatever the user is typing
    /// into an HTML artifact.
    /// </summary>
    private void FocusSearch(bool takeFocus = true)
    {
        if (BtnSidebar.IsChecked != true) BtnSidebar.IsChecked = true;   // raises BtnSidebar_Changed
        if (!takeFocus) return;
        SearchBox.Focus();
        SearchBox.SelectAll();
    }

    private void SearchBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        switch (e.Key)
        {
            case Key.Escape:
                ClearSearch();
                e.Handled = true;
                break;

            // Enter takes the top row — the whole path from "I remember a phrase" to
            // reading the thing, without the mouse. Once you're on a result, Enter
            // keeps going: the next match, then the next file. Shift+Enter reverses.
            // So the key you pressed to get here is the key that keeps you moving,
            // and you never have to leave the box you're still typing in.
            case Key.Enter when _allFiles.Count > 0:
                if (_renderedPath is not null &&
                    FindOrder.Any(r => PathEq(r.Entry.Path, _renderedPath)))
                    _ = StepFind(Keyboard.Modifiers == ModifierKeys.Shift ? -1 : +1);
                else
                    OpenSidebarItem(_allFiles[0]);
                e.Handled = true;
                break;

            // Down hands off to the list, where the normal arrow keys walk the
            // results and each one renders as you pass it.
            case Key.Down when SideList.Items.Count > 0:
                SideList.Focus();
                (SideList.ItemContainerGenerator.ContainerFromIndex(0) as ListBoxItem)?.Focus();
                e.Handled = true;
                break;
        }
    }

    // ---------- Find next / previous ----------
    // The sidebar says a file has three matches; this is what reaches the other two.
    // Steps between matches inside the open artifact, and rolls into the next file in
    // the results when it runs off the end — so one key walks every match in the
    // folder without going back to the list.

    private sealed record FindStep(int Index, int Count, string Edge);

    /// <summary>
    /// Result rows that actually contain the query. Rows that matched on filename
    /// alone are skipped: there is nothing in them to step *to*, and stopping on one
    /// would read as the search having lost its place.
    /// </summary>
    private List<SidebarItem> FindOrder => _allFiles.Where(r => r.Snippet is not null).ToList();

    /// <summary>Guards against a held-down F3 queueing a dozen navigations.</summary>
    private bool _stepping;

    /// <summary>
    /// Paints every match in the rendered page and moves to one of them.
    /// <paramref name="mode"/> is first | last | next | prev; next/prev return an
    /// <c>edge</c> of over/under instead of wrapping, because wrapping is a decision
    /// about the whole result set and belongs to the caller, not to one page.
    /// Returns null when there's nothing to search — an image, a PDF, a native render.
    /// </summary>
    private async Task<FindStep?> RunFindStep(string query, string mode)
    {
        if (!_webReady || _renderedPath is null) return null;
        var q = JsonSerializer.Serialize(query);
        var m = JsonSerializer.Serialize(mode);

        string raw;
        try
        {
            raw = await Web.CoreWebView2.ExecuteScriptAsync($$"""
                (() => {
                  const raw = {{q}}, mode = {{m}};
                  const q = raw.toLowerCase();
                  if (!q) return { i: -1, n: 0, edge: '' };

                  if (!document.getElementById('av-find-style')) {
                    const st = document.createElement('style');
                    st.id = 'av-find-style';
                    // Every match faint, the current one solid — the same amber the
                    // scroll-to flash uses, so "found" reads as one idea in the app.
                    st.textContent =
                      '::highlight(av-find-all) { background-color: rgba(232,179,57,.20); }' +
                      '::highlight(av-find-cur) { background-color: rgba(232,179,57,.75); color: #1a1400; }';
                    document.head.appendChild(st);
                  }
                  const clear = () => {
                    if (CSS.highlights) {
                      CSS.highlights.delete('av-find-all');
                      CSS.highlights.delete('av-find-cur');
                    }
                  };

                  {{TextMapJs}}

                  const t = mapText(document.body);
                  const hay = t.full.toLowerCase();
                  const starts = [];
                  for (let i = hay.indexOf(q); i >= 0; i = hay.indexOf(q, i + q.length)) starts.push(i);

                  const ranges = [];
                  for (const s of starts) {
                    const r = rangeFor(t, s, s + q.length);
                    if (r) ranges.push(r);
                  }
                  const n = ranges.length;
                  if (!n) { clear(); delete window.__avFind; return { i: -1, n: 0, edge: '' }; }

                  // Position is remembered on the page, which is also how it forgets:
                  // any navigation is a new document with no __avFind, so opening an
                  // artifact always starts at its first match.
                  const prev = window.__avFind;
                  const at = (prev && prev.q === q && prev.n === n) ? prev.i : -1;
                  let i;
                  if (mode === 'first') i = 0;
                  else if (mode === 'last') i = n - 1;
                  else if (at < 0) i = mode === 'next' ? 0 : n - 1;
                  else {
                    i = mode === 'next' ? at + 1 : at - 1;
                    if (i >= n) return { i: at, n: n, edge: 'over' };
                    if (i < 0) return { i: at, n: n, edge: 'under' };
                  }

                  if (window.Highlight && CSS.highlights) {
                    CSS.highlights.set('av-find-all', new Highlight(...ranges));
                    CSS.highlights.set('av-find-cur', new Highlight(ranges[i]));
                  }
                  // Not scrollIntoView: a range's parent can be the whole <code>
                  // block, which would scroll to the top of the file instead.
                  const rect = ranges[i].getBoundingClientRect();
                  window.scrollTo({ top: window.scrollY + rect.top - Math.max(60, window.innerHeight / 3), behavior: 'smooth' });

                  window.__avFind = { q: q, n: n, i: i };
                  return { i: i, n: n, edge: '' };
                })()
                """);
        }
        catch (Exception) { return null; }   // navigated out from under the script

        try
        {
            using var doc = JsonDocument.Parse(raw);
            if (doc.RootElement.ValueKind != JsonValueKind.Object) return null;
            return new FindStep(
                doc.RootElement.GetProperty("i").GetInt32(),
                doc.RootElement.GetProperty("n").GetInt32(),
                doc.RootElement.TryGetProperty("edge", out var e) ? e.GetString() ?? "" : "");
        }
        catch (Exception) { return null; }
    }

    /// <summary>
    /// F3 / Shift+F3. Moves one match forward or back, crossing into the next result
    /// file when the current one runs out and wrapping round at the end of the list.
    /// </summary>
    private async Task StepFind(int delta)
    {
        if (_stepping) return;

        if (_query.Length < Search.MinQueryLength)
        {
            TxtDate.Text = "nothing to step through — Ctrl+F to search";
            return;
        }

        var order = FindOrder;
        if (order.Count == 0)
        {
            TxtDate.Text = _searchRunning ? "still searching…" : $"no matches for '{_query}'";
            return;
        }

        _stepping = true;
        try
        {
            var paths = order.Select(r => r.Entry.Path).ToList();
            var at = paths.FindIndex(p => PathEq(p, _renderedPath ?? ""));

            // On a result already: try to move within it before changing files.
            if (at >= 0)
            {
                var within = await RunFindStep(_query, delta > 0 ? "next" : "prev");
                if (within is { Edge: "", Count: > 0 })
                {
                    ReportFind(within, at, paths.Count, false);
                    return;
                }
            }

            // Ran off the end of this artifact, or wasn't in the results at all.
            // Try each remaining file in turn: a file can hold a match in its source
            // that the render doesn't show — front matter, a link target — so "has a
            // hit" isn't a promise there's one on screen.
            var from = at < 0 ? (delta > 0 ? -1 : 0) : at;
            for (var hop = 1; hop <= paths.Count; hop++)
            {
                var raw = from + delta * hop;
                var idx = ((raw % paths.Count) + paths.Count) % paths.Count;
                var wrapped = raw >= paths.Count || raw < 0;

                var target = _allFiles.FirstOrDefault(r => PathEq(r.Entry.Path, paths[idx]));
                if (target is null) continue;

                EnsureOpenAndSelect(target);
                await WaitForRenderAsync();

                var landed = await RunFindStep(_query, delta > 0 ? "first" : "last");
                if (landed is { Count: > 0 })
                {
                    ReportFind(landed, idx, paths.Count, wrapped);
                    return;
                }
            }

            TxtDate.Text = $"'{_query}' isn't visible in any rendered artifact";
        }
        finally { _stepping = false; }
    }

    private void ReportFind(FindStep step, int fileIndex, int fileCount, bool wrapped)
    {
        var across = fileCount > 1 ? $" · file {fileIndex + 1} of {fileCount}" : "";
        TxtDate.Text = $"match {step.Index + 1} of {step.Count}{across}{(wrapped ? " · wrapped" : "")}";
    }

    /// <summary>
    /// Drops the match highlighting from the open page. Called when the query is
    /// cleared, so an emptied search box doesn't leave the document still marked up.
    /// </summary>
    private async Task ClearFindHighlights()
    {
        if (!_webReady || _renderedPath is null) return;
        try
        {
            await Web.CoreWebView2.ExecuteScriptAsync("""
                (() => {
                  if (CSS.highlights) {
                    CSS.highlights.delete('av-find-all');
                    CSS.highlights.delete('av-find-cur');
                  }
                  delete window.__avFind;
                })()
                """);
        }
        catch (Exception) { /* nothing rendered, or mid-navigation */ }
    }

    /// <summary>
    /// The one logically selected artifact. Two rows hold one selection between
    /// them, so exactly one of the strips has a selected item at a time.
    /// </summary>
    private FileEntry? CurrentEntry =>
        (PinnedStrip.SelectedItem as FileEntry)
        ?? (TabStrip.SelectedItem as FileEntry)
        ?? (TeamStrip.SelectedItem as FileEntry);

    /// <summary>
    /// Arrow-key and ◀ ▶ order: pinned row, then your own chronological row.
    /// Team artifacts are deliberately absent — stepping back through your own work
    /// shouldn't walk through a colleague's. They're reachable by clicking their tab.
    /// </summary>
    private List<FileEntry> NavOrder => _pinnedFiles.Concat(_files).ToList();

    /// <summary>Every open tab across all three rows, for "is anything showing at all".</summary>
    private List<FileEntry> AllTabs => _pinnedFiles.Concat(_files).Concat(_teamFiles).ToList();

    /// <summary>Selects an artifact in whichever row holds it, clearing the others.</summary>
    private void SelectEntry(string path)
    {
        // In a group that isn't the one showing: switch to it rather than leave it hidden
        if (!AllTabs.Any(f => PathEq(f.Path, path)))
        {
            var hidden = MainPool.FirstOrDefault(f => PathEq(f.Path, path));
            if (hidden is null) return;
            SetGroup(PreferredGroup(hidden));
        }

        var pinnedMatch = _pinnedFiles.FirstOrDefault(f => PathEq(f.Path, path));
        var openMatch = _files.FirstOrDefault(f => PathEq(f.Path, path));
        var teamMatch = _teamFiles.FirstOrDefault(f => PathEq(f.Path, path));
        if (pinnedMatch is null && openMatch is null && teamMatch is null) return;

        // Clear the other rows silently, so only the real selection raises an event
        _syncingSelection = true;
        if (pinnedMatch is null) PinnedStrip.SelectedItem = null;
        if (pinnedMatch is not null || teamMatch is not null) TabStrip.SelectedItem = null;
        if (pinnedMatch is not null || openMatch is not null) TeamStrip.SelectedItem = null;
        _syncingSelection = false;

        if (pinnedMatch is not null) PinnedStrip.SelectedItem = pinnedMatch;
        else if (openMatch is not null) TabStrip.SelectedItem = openMatch;
        else TeamStrip.SelectedItem = teamMatch;
    }

    private void TabStrip_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingSelection) return;
        if (TabStrip.SelectedItem is FileEntry entry)
        {
            _syncingSelection = true;
            PinnedStrip.SelectedItem = null;
            TeamStrip.SelectedItem = null;
            _syncingSelection = false;
            OnEntrySelected(entry, TabStrip);
        }
        UpdateNavButtons();
    }

    private void PinnedStrip_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingSelection) return;
        if (PinnedStrip.SelectedItem is FileEntry entry)
        {
            _syncingSelection = true;
            TabStrip.SelectedItem = null;
            TeamStrip.SelectedItem = null;
            _syncingSelection = false;
            OnEntrySelected(entry, PinnedStrip);
        }
        UpdateNavButtons();
    }

    private void TeamStrip_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingSelection) return;
        if (TeamStrip.SelectedItem is FileEntry entry)
        {
            _syncingSelection = true;
            TabStrip.SelectedItem = null;
            PinnedStrip.SelectedItem = null;
            _syncingSelection = false;
            OnEntrySelected(entry, TeamStrip);
        }
        UpdateNavButtons();
    }

    private void OnEntrySelected(FileEntry entry, ListBox strip)
    {
        _syncingSelection = true;
        var item = _allFiles.FirstOrDefault(s => s.Entry.Path == entry.Path);
        SideList.SelectedItem = item;
        if (item is not null) SideList.ScrollIntoView(item);
        _syncingSelection = false;

        strip.ScrollIntoView(entry);
        _ = ShowEntry(entry);
    }

    private void SideList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingSelection) return;
        if (SideList.SelectedItem is SidebarItem item) OpenSidebarItem(item);
    }

    /// <summary>
    /// Shows a sidebar row's artifact, reopening its tab if it was closed. Shared
    /// with the search box's Enter, so both paths behave identically.
    /// </summary>
    private void OpenSidebarItem(SidebarItem item)
    {
        EnsureOpenAndSelect(item);

        // A row that's here because the phrase is *inside* the file should land on
        // the phrase, not the top of the document — and show the rest of them, so
        // the "· 3 matches" the row promised is something you can actually reach.
        if (item.Snippet is not null && _query.Length >= Search.MinQueryLength)
            _ = ScrollToMatchAsync(_query);
    }

    /// <summary>Shows a sidebar row's artifact, reopening its tab if it was closed.</summary>
    private void EnsureOpenAndSelect(SidebarItem item)
    {
        if (item.IsClosed)
        {
            // Clicking a greyed (closed) doc reopens its tab
            _closed.Remove(item.Entry.Path);
            SaveClosed();
            Reopen(item.Entry);
        }
        SelectEntry(item.Entry.Path);
    }

    /// <summary>
    /// Puts a just-reopened artifact's tab back into the row it belongs to, in date
    /// order. One in a group that isn't showing gets no tab here: selecting it
    /// switches the view to its group, which fills the row.
    /// </summary>
    private void Reopen(FileEntry entry)
    {
        var row = InMainRow(entry) ? _files : InTeamRow(entry) ? _teamFiles : null;
        if (row is not null)
        {
            var i = 0;
            while (i < row.Count && row[i].LastWrite <= entry.LastWrite) i++;
            row.Insert(i, entry);
        }
        if (row == _teamFiles) TeamStrip.Visibility = Visibility.Visible;
        RebuildGroupBar();
        RebuildSidebar();
    }

    /// <summary>
    /// Waits for the artifact to finish rendering, then highlights every match and
    /// lands on the first. The render signals are armed synchronously by
    /// <see cref="ShowEntry"/> before it yields, so this can be started the instant
    /// the selection changes.
    /// </summary>
    private async Task ScrollToMatchAsync(string query)
    {
        try
        {
            await WaitForRenderAsync();
            var step = await RunFindStep(query, "first");
            if (step is not { Count: > 0 })
            {
                // The phrase can live in source the render doesn't display — YAML
                // front matter, an HTML attribute, a link target. Being on the right
                // file is still the win, and a silent landing beats an error.
                return;
            }

            var order = FindOrder;
            var at = order.FindIndex(r => PathEq(r.Entry.Path, _renderedPath ?? ""));
            ReportFind(step, at < 0 ? 0 : at, order.Count, false);
        }
        catch (Exception) { /* navigated away mid-render */ }
    }

    private void TabClose_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if ((sender as FrameworkElement)?.DataContext is not FileEntry entry) return;
        CloseTabs(new[] { entry });
    }

    /// <summary>Closes other tabs, keeping pinned ones — pinning means "this stays".</summary>
    private void TabCloseOthers_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if ((sender as FrameworkElement)?.DataContext is not FileEntry keep) return;
        CloseTabs(_files.Where(f => !PathEq(f.Path, keep.Path)).ToList());
    }

    private void TabCloseAll_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        CloseTabs(_files.ToList());
    }

    /// <summary>
    /// Hides tabs until their files are rewritten. Non-destructive: everything stays
    /// on disk and in the sidebar, greyed, one click from coming back.
    /// </summary>
    private void CloseTabs(IReadOnlyCollection<FileEntry> entries)
    {
        if (entries.Count == 0) return;

        var order = NavOrder;
        var currentPath = CurrentEntry?.Path;
        var fallbackIndex = currentPath is null ? -1 : order.FindIndex(f => PathEq(f.Path, currentPath));

        var pinsChanged = false;
        foreach (var entry in entries)
        {
            _closed[entry.Path] = entry.LastWrite;
            // Closing a pinned tab unpins it, rather than leaving a pin pointing at a hidden tab
            pinsChanged |= _pinnedPaths.RemoveAll(p => PathEq(p, entry.Path)) > 0;
        }
        SaveClosed();
        if (pinsChanged) SavePinned();

        foreach (var entry in entries)
        {
            var inMain = _files.FirstOrDefault(f => PathEq(f.Path, entry.Path));
            if (inMain is not null) _files.Remove(inMain);
            var inPinned = _pinnedFiles.FirstOrDefault(f => PathEq(f.Path, entry.Path));
            if (inPinned is not null) _pinnedFiles.Remove(inPinned);
            var inTeam = _teamFiles.FirstOrDefault(f => PathEq(f.Path, entry.Path));
            if (inTeam is not null) _teamFiles.Remove(inTeam);
        }

        PinnedStrip.Visibility = _pinnedFiles.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        TeamStrip.Visibility = _teamFiles.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        // Closing a group's last tab leaves nothing to show there — back to everything
        if (_group != AllGroups && _files.Count == 0) SetGroup(AllGroups);
        else RebuildGroupBar();
        RebuildSidebar();

        var remaining = AllTabs;
        if (remaining.Count == 0)
        {
            TxtEmpty.Visibility = Visibility.Visible;
            Web.Visibility = Visibility.Collapsed;
            TxtTitle.Text = "Waiting for artifacts…";
            TxtDate.Text = "";
            Title = "Artifact Viewer";
            _renderedPath = null;
        }
        else if (CurrentEntry is null)
        {
            // Selection went with a closed tab — land on its nearest surviving neighbour
            var idx = Math.Clamp(fallbackIndex < 0 ? 0 : fallbackIndex, 0, remaining.Count - 1);
            SelectEntry(remaining[idx].Path);
        }
        UpdateNavButtons();
    }

    // ---------- Pinning ----------

    private void TabMenu_Opened(object sender, RoutedEventArgs e)
    {
        if (sender is not ContextMenu menu) return;
        if (menu.DataContext is not FileEntry entry) return;

        var pinItem = menu.Items.OfType<MenuItem>().FirstOrDefault(m => (m.Tag as string) == "pin");
        if (pinItem is not null)
            pinItem.Header = IsPinned(entry.Path) ? "Unpin tab" : "Pin tab";

        // Copy says what it will actually put on the clipboard, and greys out where
        // there is nothing sensible to copy (.pdf, Office files, audio, video)
        var copyItem = menu.Items.OfType<MenuItem>().FirstOrDefault(m => (m.Tag as string) == "copy");
        if (copyItem is not null)
        {
            copyItem.Header = CanCopyImage(entry.Path) ? "Copy image" : "Copy contents";
            copyItem.IsEnabled = CanCopyText(entry.Path) || CanCopyImage(entry.Path);
        }

        // Group entries, rebuilt each time because the groups come and go. Listed
        // inline after their separator rather than in a submenu: a submenu's popup
        // takes the system's light menu colours, not this menu's.
        foreach (var stale in menu.Items.OfType<FrameworkElement>().Where(m => m.Tag is GroupAction).ToList())
            menu.Items.Remove(stale);
        var groupSeparator = menu.Items.OfType<Separator>().FirstOrDefault(s => (s.Tag as string) == "move");
        if (groupSeparator is null) return;

        var at = menu.Items.IndexOf(groupSeparator) + 1;
        void AddItem(string header, GroupAction action, string? tip = null, bool enabled = true)
        {
            var item = new MenuItem
            {
                // An underscore in a header is an access-key marker unless doubled
                Header = header.Replace("_", "__"),
                Tag = action,
                IsEnabled = enabled,
                ToolTip = tip
            };
            ToolTipService.SetShowOnDisabled(item, true);
            if (enabled) item.Click += TabGroupAction_Click;
            menu.Items.Insert(at++, item);
        }

        var groups = GroupsOf(entry);
        var tags = _tagStore.TagsOf(entry.Path);

        // Where it is now, naming the membership that comes from its folder: that one
        // is left only by moving the file, so it deliberately gets no "Remove from"
        AddItem(groups.Count == 0 ? "In no group"
                : "In " + string.Join(", ", groups.Select(g => SameGroup(g, entry.Group) ? $"{g} (folder)" : g)),
            new GroupAction(GroupActionKind.Caption, null),
            entry.Group.Length > 0
                ? $"It's in {entry.Group} because it lives in that folder. Only Move file to… takes it out."
                : null,
            enabled: false);

        const string tagTip = "Tags it into the group. The file stays where it is, so links to it keep working.";
        foreach (var g in KnownGroups())
        {
            // Skip the one that would change nothing: its folder group (if any) plus g
            // is exactly where it already is
            var after = new[] { entry.Group, g }.Where(x => x.Length > 0).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
            if (after.Count == groups.Count && after.All(a => groups.Any(b => SameGroup(a, b)))) continue;
            AddItem($"Move to {g}", new GroupAction(GroupActionKind.Move, g), tagTip);
        }
        if (tags.Count > 0 && entry.Group.Length == 0)
            AddItem("Move to Ungrouped", new GroupAction(GroupActionKind.Move, "ungrouped"), "Clears its tags. The file stays where it is.");
        AddItem("Move to new group…", new GroupAction(GroupActionKind.Move, null), tagTip);
        AddItem("Add to group…", new GroupAction(GroupActionKind.Add, null), "Tags it into another group as well, keeping the ones it's in.");
        foreach (var t in tags)
            AddItem($"Remove from {t}", new GroupAction(GroupActionKind.Remove, t));
        if (CanMoveFile(entry))
            AddItem("Move file to…", new GroupAction(GroupActionKind.MoveFile, null),
                "Moves the file itself into a group's subfolder. Its path changes, so links to it break.");
    }

    // ---------- Groups ----------

    private enum GroupActionKind { Caption, Move, Add, Remove, MoveFile }

    /// <summary>What a group entry in the tab menu does; a null group asks for one.</summary>
    private sealed record GroupAction(GroupActionKind Kind, string? Group);

    private static string GroupLabel(string group) =>
        group == AllGroups ? "All" : group == Ungrouped ? "Ungrouped" : group;

    /// <summary>Open, unpinned artifacts of every origin: what the main and team rows draw from.</summary>
    private IEnumerable<FileEntry> MainPool => _scanned.Where(f => !_closed.ContainsKey(f.Path) && !IsPinned(f.Path));

    // Folder names, so case doesn't distinguish them — and a tag naming a folder's
    // group, in whatever case, is that same group
    private static bool SameGroup(string a, string b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    // Folder groups as spelled on disk, refreshed each scan: the spelling a group is
    // shown under when a tag names it in another case
    private readonly Dictionary<string, string> _folderGroupNames = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>A group name as it's already spelled, by its folder or an existing tag; else as given.</summary>
    private string CanonicalGroup(string name) =>
        _folderGroupNames.TryGetValue(name, out var folder) ? folder
        : _tagStore.Groups.FirstOrDefault(g => SameGroup(g, name)) ?? name;

    /// <summary>Every group a file is in: its folder group first, then its tags.</summary>
    private List<string> GroupsOf(FileEntry f)
    {
        var groups = new List<string>();
        if (f.Group.Length > 0) groups.Add(f.Group);
        foreach (var tag in _tagStore.TagsOf(f.Path))
            if (!groups.Any(g => SameGroup(g, tag)))
                groups.Add(CanonicalGroup(tag));
        return groups;
    }

    private bool IsMember(FileEntry f, string group) =>
        group.Length > 0 && (SameGroup(f.Group, group) || _tagStore.TagsOf(f.Path).Any(t => SameGroup(t, group)));

    private bool IsUngrouped(FileEntry f) => f.Group.Length == 0 && _tagStore.TagsOf(f.Path).Count == 0;

    private bool IsSpecificGroup => _group != AllGroups && _group != Ungrouped;

    /// <summary>
    /// Whether the main row shows it under the current group. All is your own files
    /// plus outside ones tagged in; Ungrouped is your own in no group at all; a group
    /// is everything in it, a team artifact included — which leaves the team row for
    /// as long as its group is showing, so it's never on screen twice.
    /// </summary>
    private bool InMainRow(FileEntry f) =>
        f.Origin == ArtifactOrigin.Team ? IsSpecificGroup && IsMember(f, _group)
        : _group == AllGroups ? true
        : _group == Ungrouped ? f.Origin == ArtifactOrigin.Mine && IsUngrouped(f)
        : IsMember(f, _group);

    private bool InTeamRow(FileEntry f) => f.Origin == ArtifactOrigin.Team && !InMainRow(f);

    /// <summary>The group to switch to so a file that's out of view can be shown: its folder group, else its first tag.</summary>
    private string PreferredGroup(FileEntry f)
    {
        var groups = GroupsOf(f);
        return groups.Count > 0 ? groups[0] : Ungrouped;
    }

    /// <summary>Every group there is, folder and tagged, each once, by name.</summary>
    private List<string> KnownGroups()
    {
        var names = new List<string>();
        foreach (var g in _folderGroupNames.Values.Concat(_tagStore.Groups))
            if (!names.Any(n => SameGroup(n, g))) names.Add(CanonicalGroup(g));
        return names.OrderBy(n => n, StringComparer.OrdinalIgnoreCase).ToList();
    }

    /// <summary>
    /// All, Ungrouped, then each group by name, with open-tab counts. A file counts
    /// once in every group it's in. A group with no open tabs gets no chip — a folder
    /// of closed files isn't somewhere to switch to.
    /// </summary>
    private List<GroupChip> GroupChips()
    {
        var pool = MainPool.ToList();
        var chips = new List<GroupChip>
        {
            new(AllGroups, GroupLabel(AllGroups), pool.Count(f => f.Origin != ArtifactOrigin.Team))
        };
        var loose = pool.Count(f => f.Origin == ArtifactOrigin.Mine && IsUngrouped(f));
        if (loose > 0 || _group == Ungrouped) chips.Add(new(Ungrouped, GroupLabel(Ungrouped), loose));
        chips.AddRange(pool
            .SelectMany(GroupsOf)
            .GroupBy(g => g, StringComparer.OrdinalIgnoreCase)
            .OrderBy(g => g.Key, StringComparer.OrdinalIgnoreCase)
            .Select(g => new GroupChip(g.First(), g.First(), g.Count())));
        return chips;
    }

    /// <summary>Redraws the switcher. It stays hidden until a group exists, so a flat folder looks as it always did.</summary>
    private void RebuildGroupBar()
    {
        var chips = GroupChips();
        _syncingSelection = true;
        _groupChips.Clear();
        foreach (var chip in chips) _groupChips.Add(chip);
        GroupStrip.SelectedItem = chips.FirstOrDefault(c => SameGroup(c.Key, _group));
        _syncingSelection = false;
        GroupStrip.Visibility = chips.Any(c => c.Key != AllGroups && c.Key != Ungrouped)
            ? Visibility.Visible : Visibility.Collapsed;
    }

    /// <summary>Points the main row at a group and remembers it; selection is the caller's business.</summary>
    private void SetGroup(string group)
    {
        if (_group != group) SaveSetting("group", group);
        _group = group;

        var currentPath = CurrentEntry?.Path;
        var onPinned = PinnedStrip.SelectedItem is not null;
        _syncingSelection = true;
        _files.Clear();
        _teamFiles.Clear();
        foreach (var f in MainPool)
        {
            if (InMainRow(f)) _files.Add(f);
            else if (InTeamRow(f)) _teamFiles.Add(f);
        }
        // Still in view after the switch (group → All, or a team artifact changing
        // rows): it stays selected, silently, since it's already what's rendered
        if (currentPath is not null && !onPinned)
        {
            var inMain = _files.FirstOrDefault(f => PathEq(f.Path, currentPath));
            var inTeam = _teamFiles.FirstOrDefault(f => PathEq(f.Path, currentPath));
            if (inMain is not null) TabStrip.SelectedItem = inMain;
            else if (inTeam is not null) TeamStrip.SelectedItem = inTeam;
        }
        _syncingSelection = false;
        TeamStrip.Visibility = _teamFiles.Count == 0 ? Visibility.Collapsed : Visibility.Visible;

        RebuildGroupBar();
        UpdateNavButtons();
    }

    /// <summary>Switches group as the user does: lands on its newest tab unless what's showing is still in view.</summary>
    private void ShowGroup(string group)
    {
        SetGroup(group);
        if (CurrentEntry is null && _files.Count > 0) SelectEntry(_files[^1].Path);
    }

    private void GroupStrip_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingSelection) return;
        if (GroupStrip.SelectedItem is GroupChip chip) ShowGroup(chip.Key);
    }

    /// <summary>
    /// The group-name rules, shared by tags and folders since a tag and a folder of
    /// the same name are one group: a legal folder name, not starting or ending with a
    /// dot, and none of the words the commands give a meaning of their own.
    /// </summary>
    private static string ValidGroupName(string group)
    {
        group = group.Trim();
        if (group.Length == 0) throw new InvalidOperationException("a group needs a name");
        if (group.IndexOfAny(System.IO.Path.GetInvalidFileNameChars()) >= 0
            || group.StartsWith('.') || group.EndsWith('.') || group == AllGroups
            || string.Equals(group, "all", StringComparison.OrdinalIgnoreCase)
            || string.Equals(group, "ungrouped", StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException($"'{group}' can't be used as a group name");
        return group;
    }

    private static bool IsUngroupedWord(string group) =>
        string.Equals(group.Trim(), "ungrouped", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// "Move" as it is now: tags a file into exactly one group, leaving any others it
    /// was tagged into, or with "ungrouped" clears its tags. The file stays where it
    /// is. Its folder group isn't touched — only moving the file changes that — so
    /// moving it to its own folder's group just clears the tags.
    /// </summary>
    private string TagMove(FileEntry entry, string group)
    {
        var clear = IsUngroupedWord(group);
        var name = clear ? Ungrouped : CanonicalGroup(ValidGroupName(group));
        var tags = clear || SameGroup(name, entry.Group) ? new List<string>() : new List<string> { name };
        if (_tagStore.Set(entry.Path, tags)) CommitTags();
        return DescribeGroups(entry);
    }

    /// <summary>"tag": into another group as well, keeping the ones it's in.</summary>
    private string AddTag(FileEntry entry, string group)
    {
        if (IsUngroupedWord(group))
            throw new InvalidOperationException("tag adds a group — to take a file out of all its tagged groups, use move <file> | ungrouped");
        var name = CanonicalGroup(ValidGroupName(group));
        if (IsMember(entry, name)) return $"already in {name}: {DescribeGroups(entry)}";
        _tagStore.Add(entry.Path, name);
        CommitTags();
        return DescribeGroups(entry);
    }

    /// <summary>"untag": out of one tagged group. Not out of its folder group, which only moving the file does.</summary>
    private string RemoveTag(FileEntry entry, string group)
    {
        var name = group.Trim();
        var tagged = _tagStore.TagsOf(entry.Path).FirstOrDefault(t => SameGroup(t, name));
        if (tagged is null)
        {
            if (entry.Group.Length > 0 && SameGroup(entry.Group, name))
                throw new InvalidOperationException(
                    $"'{entry.Name}' is in {entry.Group} because it lives in that folder, not by a tag — only moving the file takes it out (move --file <file> | <group or ungrouped>)");
            throw new InvalidOperationException($"'{entry.Name}' isn't tagged into '{name}' ({DescribeGroups(entry)})");
        }
        _tagStore.Remove(entry.Path, tagged);
        CommitTags();
        return DescribeGroups(entry);
    }

    /// <summary>Writes the tags and redraws. The view stays where it is, so a row of tabs can be filed one after another.</summary>
    private void CommitTags()
    {
        Exception? failed = null;
        try { _tagStore.Save(); }
        catch (Exception ex) { failed = ex; }
        Rescan(selectLatest: false);
        if (failed is not null)
            throw new InvalidOperationException($"the change shows, but couldn't be saved to {_tagStore.FilePath}: {failed.Message}");
    }

    /// <summary>A command's answer: the file, every group it's now in, and anything worth knowing about it.</summary>
    private string DescribeGroups(FileEntry entry)
    {
        var groups = GroupsOf(entry);
        var where = groups.Count == 0 ? "in no group"
            : "in " + string.Join(", ", groups.Select(g => SameGroup(g, entry.Group) ? $"{g} (folder)" : g));
        var notes = new List<string>();
        if (_tagStore.LoadError is { } err) notes.Add(err);
        if (entry.Origin == ArtifactOrigin.External && groups.Count == 0)
            notes.Add("it's outside your folders, so it has left the viewer");
        if (entry.Missing || (entry.Origin != ArtifactOrigin.Mine && !File.Exists(entry.Path)))
            notes.Add("missing: nothing is at that path");
        else if (_unwatchedExternals.Contains(entry.Path))
            notes.Add(_externalWatchers.Count >= MaxExternalWatchers
                ? $"not watched for changes: {MaxExternalWatchers} outside files already are, so it refreshes only with other rescans"
                : "not watched for changes: its folder isn't reachable");
        return $"{entry.Path} — {where}{(notes.Count > 0 ? " (" + string.Join("; ", notes) + ")" : "")}";
    }

    /// <summary>Whether "Move file to" applies: your own file, directly in the watch folder or in a group's folder.</summary>
    private bool CanMoveFile(FileEntry entry)
    {
        if (entry.Origin != ArtifactOrigin.Mine || entry.Missing) return false;
        var dir = System.IO.Path.GetDirectoryName(entry.Path) ?? "";
        return PathEq(dir, _watchDir.TrimEnd('\\')) || entry.Group.Length > 0;
    }

    /// <summary>
    /// Moves an artifact's file into a group's subfolder, creating it if need be, or
    /// back to the watch folder for "ungrouped". Its path changes, so this is the one
    /// that breaks links. Never overwrites: a file of that name already there is
    /// reported and nothing moves. Pinned and closed state and tags follow the file.
    /// The view stays where it is, so a row of tabs can be filed one after another.
    /// </summary>
    private string MoveToGroup(FileEntry entry, string group)
    {
        var name = IsUngroupedWord(group) ? Ungrouped : CanonicalGroup(ValidGroupName(group));
        if (entry.Origin == ArtifactOrigin.Team)
            throw new InvalidOperationException("team artifacts are never moved — tag it instead: move <file> | <group>");
        if (!CanMoveFile(entry))
            throw new InvalidOperationException(
                "only files directly in your watch folder or one of its groups can be moved — tag it instead: move <file> | <group>");
        if (SameGroup(name, entry.Group))
            throw new InvalidOperationException($"'{entry.Name}' is already in {GroupLabel(entry.Group)}");

        var dir = name.Length == 0 ? _watchDir : System.IO.Path.Combine(_watchDir, name);
        var dst = System.IO.Path.Combine(dir, entry.Name);
        if (File.Exists(dst))
            throw new InvalidOperationException($"'{entry.Name}' already exists in {GroupLabel(name)} — not moved");

        Directory.CreateDirectory(dir);
        File.Move(entry.Path, dst);   // no overwrite: throws if a file appeared there meanwhile

        var pin = _pinnedPaths.FindIndex(p => PathEq(p, entry.Path));
        if (pin >= 0) { _pinnedPaths[pin] = dst; SavePinned(); }
        if (_closed.Remove(entry.Path, out var closedAt)) { _closed[dst] = closedAt; SaveClosed(); }
        // Tags follow the file; a tag naming the folder it now sits in says nothing more
        var tagsChanged = _tagStore.Rename(entry.Path, dst);
        if (name.Length > 0) tagsChanged |= _tagStore.Remove(dst, name);
        if (tagsChanged) TrySaveTags();

        var wasCurrent = PathEq(CurrentEntry?.Path ?? "", entry.Path);
        Rescan(selectLatest: false);
        // Keep it showing where it's still in view (All, or the pinned row); otherwise
        // the rescan has already landed on a neighbour and the view stays put
        if (wasCurrent && AllTabs.Any(f => PathEq(f.Path, dst))) SelectEntry(dst);
        return dst;
    }

    private ArtifactOrigin OriginOf(string path) =>
        GroupTags.IsUnder(path, _watchDir) ? ArtifactOrigin.Mine
        : _teamDir is not null && GroupTags.IsUnder(path, _teamDir) ? ArtifactOrigin.Team
        : ArtifactOrigin.External;

    /// <summary>The folder group a path would scan into: its folder, if that's a subfolder the scan reads.</summary>
    private string FolderGroupOf(string path)
    {
        var dir = System.IO.Path.GetDirectoryName(path);
        if (dir is null || !PathEq(System.IO.Path.GetDirectoryName(dir) ?? "", _watchDir.TrimEnd('\\'))) return Ungrouped;
        var info = new DirectoryInfo(dir);
        if (info.Name.StartsWith('.') || _ignore.Ignores(info.Name)) return Ungrouped;
        try
        {
            if (info.Attributes.HasFlag(FileAttributes.Hidden)) return Ungrouped;
        }
        catch (Exception) { /* gone: no group to speak of */ }
        return info.Name;
    }

    /// <summary>
    /// An entry for a tagged file the folder scans didn't produce. Null for one the
    /// viewer can't render, or one inside the watch folder that's gone (its tags are
    /// pruned); a missing file anywhere else comes back greyed rather than vanishing.
    /// </summary>
    private FileEntry? TaggedEntry(string path)
    {
        if (!SupportedExtensions.Contains(System.IO.Path.GetExtension(path).ToLowerInvariant())) return null;
        var origin = OriginOf(path);
        var group = origin == ArtifactOrigin.Mine ? FolderGroupOf(path) : Ungrouped;
        try
        {
            var fi = new FileInfo(path);
            if (fi.Exists) return new FileEntry(fi.FullName, fi.Name, fi.LastWriteTime, origin, group);
        }
        catch (Exception) { /* unusable path: as good as missing */ }
        return origin == ArtifactOrigin.Mine
            ? null
            : new FileEntry(path, System.IO.Path.GetFileName(path), DateTime.MinValue, origin, group, Missing: true);
    }

    /// <summary>
    /// One watcher per tagged file the folder watchers don't cover, up to the cap.
    /// Re-run each scan, so a folder that comes back online gets its watcher then.
    /// </summary>
    private void SyncExternalWatchers()
    {
        var wanted = _tagStore.Paths.Where(NeedsOwnWatcher).ToHashSet(StringComparer.OrdinalIgnoreCase);
        foreach (var path in _externalWatchers.Keys.Where(p => !wanted.Contains(p)).ToList())
        {
            _externalWatchers[path].Dispose();
            _externalWatchers.Remove(path);
        }

        _unwatchedExternals.Clear();
        foreach (var path in wanted.OrderBy(p => p, StringComparer.OrdinalIgnoreCase))
        {
            if (_externalWatchers.ContainsKey(path)) continue;
            var dir = System.IO.Path.GetDirectoryName(path);
            if (_externalWatchers.Count >= MaxExternalWatchers || dir is null || !Directory.Exists(dir))
            {
                _unwatchedExternals.Add(path);
                continue;
            }
            try
            {
                var watcher = new FileSystemWatcher(dir, System.IO.Path.GetFileName(path))
                {
                    NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.Size,
                    IncludeSubdirectories = false,
                    EnableRaisingEvents = true
                };
                FileSystemEventHandler onChange = (_, _) => Dispatcher.Invoke(BumpDebounce);
                watcher.Created += onChange;
                watcher.Changed += onChange;
                watcher.Deleted += onChange;
                // Not followed: outside its folders the viewer can't tell a rename from
                // an editor's save dance, so a renamed file goes grey instead
                watcher.Renamed += (_, _) => Dispatcher.Invoke(BumpDebounce);
                _externalWatchers[path] = watcher;
            }
            catch (Exception) { _unwatchedExternals.Add(path); }
        }
    }

    /// <summary>Not covered already: the watch folder's watcher is recursive, the team folder's covers its top level.</summary>
    private bool NeedsOwnWatcher(string path) =>
        !GroupTags.IsUnder(path, _watchDir)
        && !(_teamDir is not null && PathEq(System.IO.Path.GetDirectoryName(path) ?? "", _teamDir.TrimEnd('\\')));

    private void TabGroupAction_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (sender is not MenuItem { Tag: GroupAction action, DataContext: FileEntry entry }) return;

        try
        {
            switch (action.Kind)
            {
                case GroupActionKind.Move:
                {
                    var group = action.Group ?? PromptForGroup("New group", "Move", Array.Empty<string>());
                    if (group is null) return;
                    TagMove(entry, group);
                    break;
                }
                case GroupActionKind.Add:
                {
                    var group = PromptForGroup("Add to group", "Add",
                        KnownGroups().Where(g => !IsMember(entry, g)));
                    if (group is null) return;
                    AddTag(entry, group);
                    break;
                }
                case GroupActionKind.Remove:
                    RemoveTag(entry, action.Group!);
                    break;
                case GroupActionKind.MoveFile:
                {
                    var targets = KnownGroups().Where(g => !SameGroup(g, entry.Group)).ToList();
                    if (entry.Group.Length > 0) targets.Insert(0, GroupLabel(Ungrouped));
                    var group = PromptForGroup("Move file to", "Move file", targets,
                        "Moves the file itself into the group's folder. Its path changes, so links to it break — to group it without that, use Move to instead.");
                    if (group is null) return;
                    var dst = MoveToGroup(entry, group);
                    TxtDate.Text = $"moved → {System.IO.Path.GetRelativePath(_watchDir, dst)}";
                    return;
                }
                default:
                    return;
            }
            var now = GroupsOf(entry);
            TxtDate.Text = now.Count == 0 ? "in no group" : $"in {string.Join(", ", now)}";
        }
        catch (Exception ex) { TxtDate.Text = $"failed: {ex.Message}"; }
    }

    /// <summary>
    /// A small dialog in the app's own colours: the existing groups as one-click
    /// chips, and a box for a new one. Null when cancelled or left empty.
    /// </summary>
    private string? PromptForGroup(string title, string okText, IEnumerable<string> suggestions, string? note = null)
    {
        static System.Windows.Media.SolidColorBrush Rgb(byte r, byte g, byte b) =>
            new(System.Windows.Media.Color.FromRgb(r, g, b));

        string? picked = null;
        Window? dlg = null;
        var panel = new StackPanel { Margin = new Thickness(14) };

        if (note is not null)
            panel.Children.Add(new TextBlock
            {
                Text = note, Foreground = Rgb(0x9A, 0x9A, 0x9A), FontSize = 12,
                TextWrapping = TextWrapping.Wrap, MaxWidth = 340, Margin = new Thickness(0, 0, 0, 10)
            });

        var list = suggestions.ToList();
        if (list.Count > 0)
        {
            var chips = new WrapPanel { MaxWidth = 340, Margin = new Thickness(0, 0, 0, 6) };
            foreach (var s in list)
            {
                var chip = new Button
                {
                    Content = s, Style = (Style)FindResource("NavButton"), FontSize = 12,
                    Padding = new Thickness(9, 3, 9, 3), Margin = new Thickness(0, 0, 5, 5),
                    Background = Rgb(0x2D, 0x2D, 0x30)
                };
                chip.Click += (_, _) => { picked = s; dlg!.DialogResult = true; };
                chips.Children.Add(chip);
            }
            panel.Children.Add(chips);
            panel.Children.Add(new TextBlock
            {
                Text = "or a new group:", Foreground = Rgb(0x8A, 0x8A, 0x8A), FontSize = 11,
                Margin = new Thickness(0, 0, 0, 4)
            });
        }

        var box = new TextBox
        {
            Background = Rgb(0x1C, 0x1C, 0x1C),
            Foreground = System.Windows.Media.Brushes.Gainsboro,
            CaretBrush = System.Windows.Media.Brushes.Gainsboro,
            BorderBrush = Rgb(0x3F, 0x3F, 0x46),
            Padding = new Thickness(7, 5, 7, 5), FontSize = 13, MinWidth = 260
        };
        var ok = new Button { Content = okText, IsDefault = true, Style = (Style)FindResource("NavButton"), FontSize = 12 };
        var cancel = new Button { Content = "Cancel", IsCancel = true, Style = (Style)FindResource("NavButton"), FontSize = 12 };
        panel.Children.Add(box);
        panel.Children.Add(new StackPanel
        {
            Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right,
            Margin = new Thickness(0, 10, 0, 0), Children = { cancel, ok }
        });

        dlg = new Window
        {
            Title = title, Owner = this, WindowStartupLocation = WindowStartupLocation.CenterOwner,
            SizeToContent = SizeToContent.WidthAndHeight, ResizeMode = ResizeMode.NoResize, ShowInTaskbar = false,
            Background = Background, Content = panel
        };
        ok.Click += (_, _) => dlg.DialogResult = true;
        dlg.Loaded += (_, _) => box.Focus();
        if (dlg.ShowDialog() != true) return null;
        return picked ?? (box.Text.Trim().Length > 0 ? box.Text.Trim() : null);
    }

    private void TabPin_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if ((sender as FrameworkElement)?.DataContext is not FileEntry entry) return;

        if (IsPinned(entry.Path)) _pinnedPaths.RemoveAll(p => PathEq(p, entry.Path));
        else _pinnedPaths.Add(entry.Path);
        SavePinned();

        // Rescan rebuilds both rows from the pinned list; keep the same artifact showing
        Rescan(selectLatest: false);
        SelectEntry(entry.Path);
        UpdateNavButtons();
    }

    private void SideTrash_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if ((sender as FrameworkElement)?.DataContext is not SidebarItem item) return;
        // A file outside your folders is only here because it was tagged — not the
        // viewer's to delete (the button is hidden for these; this is the backstop)
        if (item.Entry.Origin == ArtifactOrigin.External || item.Entry.Missing) return;
        try
        {
            Microsoft.VisualBasic.FileIO.FileSystem.DeleteFile(
                item.Entry.Path,
                Microsoft.VisualBasic.FileIO.UIOption.OnlyErrorDialogs,
                Microsoft.VisualBasic.FileIO.RecycleOption.SendToRecycleBin);
        }
        catch (Exception ex)
        {
            MessageBox.Show(this, ex.Message, "Delete failed", MessageBoxButton.OK, MessageBoxImage.Warning);
            return;
        }
        // The watcher's Deleted event triggers the rescan that removes it from both lists
    }

    /// <summary>
    /// Showing the sidebar takes its width out of the tab strip beside it, so a strip
    /// that was scrolled to the selected tab can end up with that tab half off the
    /// right edge — and the selected tab is usually the newest one, at the far right.
    /// Re-scroll after the layout settles, or it stays clipped until the next selection.
    /// </summary>
    private void BtnSidebar_Changed(object sender, RoutedEventArgs e)
    {
        Sidebar.Visibility = BtnSidebar.IsChecked == true ? Visibility.Visible : Visibility.Collapsed;

        Dispatcher.BeginInvoke(() =>
        {
            if (TabStrip.SelectedItem is FileEntry tab) TabStrip.ScrollIntoView(tab);
            if (PinnedStrip.SelectedItem is FileEntry pinned) PinnedStrip.ScrollIntoView(pinned);
            if (TeamStrip.SelectedItem is FileEntry shared) TeamStrip.ScrollIntoView(shared);
        }, System.Windows.Threading.DispatcherPriority.Loaded);
    }

    private void BtnPrev_Click(object sender, RoutedEventArgs e) => Step(-1);
    private void BtnNext_Click(object sender, RoutedEventArgs e) => Step(+1);

    private void Step(int delta)
    {
        var order = NavOrder;
        if (order.Count == 0) return;
        var current = CurrentEntry;
        var at = current is null ? -1 : order.FindIndex(f => PathEq(f.Path, current.Path));
        var idx = Math.Clamp((at < 0 ? 0 : at) + delta, 0, order.Count - 1);
        SelectEntry(order[idx].Path);
    }

    private void UpdateNavButtons()
    {
        var order = NavOrder;
        var current = CurrentEntry;
        var at = current is null ? -1 : order.FindIndex(f => PathEq(f.Path, current.Path));

        // A team artifact isn't in the navigable order, so `at` is -1 while one is
        // showing. Leave the arrows live anyway — they're the way back into your own
        // stream, and disabling them would strand you on a colleague's tab.
        var offOrder = at < 0 && current is not null && order.Count > 0;
        BtnPrev.IsEnabled = at > 0 || offOrder;
        BtnNext.IsEnabled = (at >= 0 && at < order.Count - 1) || offOrder;
        TxtCounter.Text = order.Count == 0 || at < 0 ? "" : $"{at + 1} / {order.Count}";
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern short GetKeyState(int nVirtKey);

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern IntPtr GetForegroundWindow();

    private bool IsForeground()
    {
        try
        {
            return GetForegroundWindow() == new System.Windows.Interop.WindowInteropHelper(this).Handle;
        }
        catch (Exception) { return IsActive; }
    }

    private static bool IsKeyHeld(int vk) => (GetKeyState(vk) & 0x8000) != 0;

    /// <summary>
    /// App shortcuts, intercepted from the thread's message queue.
    /// <para>
    /// Needed because after every render, keyboard focus sits inside WebView2's own
    /// child window. Those key messages never reach WPF's input system, so
    /// <see cref="Window_PreviewKeyDown"/> alone means the shortcuts work exactly once
    /// — until the first artifact loads. Disabling the browser's accelerator keys
    /// stops Chromium acting on them but doesn't hand them to WPF either.
    /// </para>
    /// Only the app's own combinations are claimed, so typing inside an HTML artifact
    /// is unaffected.
    /// </summary>
    private void OnThreadPreprocessMessage(ref System.Windows.Interop.MSG msg, ref bool handled)
    {
        const int WmKeyDown = 0x0100, WmSysKeyDown = 0x0104;
        if (msg.message != WmKeyDown && msg.message != WmSysKeyDown) return;
        if (!IsActive) return;   // another window has focus; not ours to claim

        const int VkShift = 0x10, VkControl = 0x11, VkMenu = 0x12;
        const int VkLeft = 0x25, VkRight = 0x27, VkZero = 0x30, VkNumPad0 = 0x60;
        const int VkF = 0x46, VkF3 = 0x72;
        const int VkAdd = 0x6B, VkSubtract = 0x6D, VkOemPlus = 0xBB, VkOemMinus = 0xBD;

        // Modifiers via Win32: WPF's key state isn't updated by messages aimed at
        // the WebView2 child window
        var alt = IsKeyHeld(VkMenu);
        var ctrl = IsKeyHeld(VkControl);
        var shift = IsKeyHeld(VkShift);
        var vk = (int)msg.wParam;

        // F3 / Shift+F3 — next and previous match, unmodified, as every other app
        // on this machine spells it.
        if (!ctrl && !alt && vk == VkF3)
        {
            _ = StepFind(shift ? -1 : +1);
            handled = true;
            return;
        }

        if (alt && !ctrl)
        {
            if (vk == VkLeft) { Step(-1); handled = true; }
            else if (vk == VkRight) { Step(+1); handled = true; }
        }
        else if (ctrl && !alt)
        {
            // Ctrl+F and Ctrl+Shift+F both open the search box. Ctrl+F was claimed
            // late and deliberately: AreBrowserAcceleratorKeysEnabled is off, which
            // took Chromium's find bar away and put nothing back, so Ctrl+F has been
            // a dead key in a document viewer. The cost is that an HTML artifact
            // running its own Ctrl+F handler no longer sees it — rare, and it still
            // has its own on-page controls.
            if (vk == VkF) { FocusSearch(); handled = true; }
            // Shift is not excluded below on purpose: Ctrl+Shift+= is how Ctrl++ is
            // actually typed on a US layout, and zoom has always accepted it.
            else if (vk is VkOemPlus or VkAdd) { StepZoom(+0.1); handled = true; }
            else if (vk is VkOemMinus or VkSubtract) { StepZoom(-0.1); handled = true; }
            else if (vk is VkZero or VkNumPad0) { SetZoom(1.0); handled = true; }
        }
    }

    private void Window_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (Keyboard.Modifiers == ModifierKeys.Alt)
        {
            var key = e.Key == Key.System ? e.SystemKey : e.Key;
            if (key == Key.Left) { Step(-1); e.Handled = true; }
            else if (key == Key.Right) { Step(+1); e.Handled = true; }
            return;
        }

        if (e.Key == Key.F3)
        {
            _ = StepFind(Keyboard.Modifiers == ModifierKeys.Shift ? -1 : +1);
            e.Handled = true;
            return;
        }

        if (e.Key == Key.F &&
            (Keyboard.Modifiers == ModifierKeys.Control ||
             Keyboard.Modifiers == (ModifierKeys.Control | ModifierKeys.Shift)))
        {
            FocusSearch();
            e.Handled = true;
            return;
        }

        if (Keyboard.Modifiers == ModifierKeys.Control)
        {
            switch (e.Key)
            {
                case Key.OemPlus or Key.Add:
                    StepZoom(+0.1); e.Handled = true; break;
                case Key.OemMinus or Key.Subtract:
                    StepZoom(-0.1); e.Handled = true; break;
                case Key.D0 or Key.NumPad0:
                    SetZoom(1.0); e.Handled = true; break;
            }
        }
    }

    // ---------- Zoom ----------

    private const double ZoomMin = 0.5, ZoomMax = 3.0;
    private double _zoom = 1.0;

    private void StepZoom(double delta) => SetZoom(_zoom + delta);

    private void SetZoom(double zoom)
    {
        _zoom = Math.Clamp(Math.Round(zoom, 2), ZoomMin, ZoomMax);
        ApplyZoom();
        TxtDate.Text = $"zoom {_zoom * 100:0}%";
        SaveSetting("zoom", _zoom.ToString(System.Globalization.CultureInfo.InvariantCulture));
    }

    /// <summary>Reapplied after every navigation — WebView2 doesn't carry it across.</summary>
    private void ApplyZoom()
    {
        if (_webReady) Web.ZoomFactor = _zoom;
    }

    private void BtnPin_Changed(object sender, RoutedEventArgs e) => Topmost = BtnPin.IsChecked == true;

    private void BtnFolder_Click(object sender, RoutedEventArgs e) =>
        Process.Start(new ProcessStartInfo("explorer.exe", $"\"{_watchDir}\"") { UseShellExecute = true });

    private void BtnFolder_RightClick(object sender, MouseButtonEventArgs e)
    {
        var dlg = new Microsoft.Win32.OpenFolderDialog
        {
            Title = "Choose folder to watch",
            InitialDirectory = _watchDir
        };
        if (dlg.ShowDialog(this) != true || string.Equals(dlg.FolderName, _watchDir, StringComparison.OrdinalIgnoreCase))
            return;

        _watchDir = dlg.FolderName;
        Directory.CreateDirectory(_watchDir);
        SaveSetting("watchDir", _watchDir);
        // Tags live in the watch folder they describe; the next rescan reads the new one's
        _tagStore.Rebase(_watchDir);

        if (_watcher is not null) _watcher.Path = _watchDir;
        if (_webReady)
        {
            Web.CoreWebView2.ClearVirtualHostNameToFolderMapping(Renderers.VirtualHost);
            Web.CoreWebView2.SetVirtualHostNameToFolderMapping(
                Renderers.VirtualHost, _watchDir, CoreWebView2HostResourceAccessKind.Allow);
        }
        Rescan(selectLatest: true);
    }

    // ---------- Rendering ----------

    private async Task ShowEntry(FileEntry entry)
    {
        if (!_webReady) return;

        var ext = System.IO.Path.GetExtension(entry.Path).ToLowerInvariant();

        // Arm the render-settled signals before navigating (see _renderSignal) — and
        // synchronously, before this method first yields. ExportPdf calls SelectEntry
        // and then immediately awaits WaitForRenderAsync, so arming any later would
        // leave the export waiting on the *previous* render's already-completed
        // signal and printing the page it replaced.
        _expectRenderSignal = ext is ".md" or ".markdown" or ".ipynb" or ".docx" or ".xlsx" or ".csv" or ".tsv" or ".svg"
            || CodeExtensions.Contains(ext);
        _renderSignal = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        _navSignal = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);

        var gen = ++_showGeneration;
        await _showLock.WaitAsync();
        try
        {
            // Superseded while queued — the newer selection is already on its way
            if (gen == _showGeneration) await ShowEntryCore(entry, ext, gen);
        }
        finally { _showLock.Release(); }
    }

    /// <summary>
    /// Builds the render, then commits to it. Nothing user-visible moves until the
    /// navigation is certain: a read that fails (file locked by its writer, or deleted
    /// between the scan and here) used to leave the title bar, current.txt and
    /// tabs.json all naming a document that never reached the screen.
    /// </summary>
    private async Task ShowEntryCore(FileEntry entry, string ext, int gen)
    {
        var v = entry.LastWrite.Ticks;
        string url;
        // A tagged file that isn't there: say so in its place, rather than an error
        // in the title bar with the previous document left on screen under its name
        var missing = entry.Missing || (entry.Origin == ArtifactOrigin.External && !File.Exists(entry.Path));

        if (missing)
        {
            var page = System.IO.Path.Combine(_renderDir, "missing.html");
            var groups = entry.Groups.Length > 0 ? entry.Groups : "a group";
            await File.WriteAllTextAsync(page, Renderers.BuildMissingHtml(entry.Name, entry.Path, groups));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/missing.html?v={DateTime.Now.Ticks}";
        }
        else if (ext is ".md" or ".markdown")
        {
            var text = await ReadTextWithRetry(entry.Path);
            if (gen != _showGeneration) return;
            if (text is null) { ShowUnreadable(entry); return; }
            // Served from a cache file via its own virtual host: a real https origin
            // (NavigateToString's about:blank origin breaks dynamic ESM imports like mermaid)
            var rendered = System.IO.Path.Combine(_renderDir, "current.html");
            await File.WriteAllTextAsync(rendered, Renderers.WithBase(Renderers.BuildMarkdownHtml(text), FolderUrl(entry)));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/current.html?v={v}";
        }
        else if (ext == ".ipynb")
        {
            var text = await ReadTextWithRetry(entry.Path);
            if (gen != _showGeneration) return;
            if (text is null) { ShowUnreadable(entry); return; }
            var rendered = System.IO.Path.Combine(_renderDir, "current.html");
            await File.WriteAllTextAsync(rendered, Renderers.WithBase(Renderers.BuildNotebookHtml(text), FolderUrl(entry)));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/current.html?v={v}";
        }
        else if (ext is ".docx" or ".xlsx")
        {
            // Copied beside the render page so the fetch is same-origin
            // (cross-virtual-host fetches are blocked by CORS)
            var cached = System.IO.Path.Combine(_renderDir, "current" + ext);
            var copied = await CopyWithRetry(entry.Path, cached);
            if (gen != _showGeneration) return;
            if (!copied) { ShowUnreadable(entry); return; }
            var page = System.IO.Path.Combine(_renderDir, "office.html");
            await File.WriteAllTextAsync(page, Renderers.BuildOfficeHtml(ext, v));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/office.html?v={v}";
        }
        else if (ext is ".csv" or ".tsv")
        {
            var text = await ReadTextWithRetry(entry.Path);
            if (gen != _showGeneration) return;
            if (text is null) { ShowUnreadable(entry); return; }
            var page = System.IO.Path.Combine(_renderDir, "csv.html");
            await File.WriteAllTextAsync(page, Renderers.BuildCsvHtml(text, ext == ".tsv" ? '\t' : ','));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/csv.html?v={v}";
        }
        else if (ext == ".sql")
        {
            // Scripts are read by scanning for the next definition, so batches get
            // banded backgrounds, a sticky object header, and a jump index. Falls back
            // to the plain code shell on its own when there's nothing to delimit.
            var text = await ReadTextWithRetry(entry.Path);
            if (gen != _showGeneration) return;
            if (text is null) { ShowUnreadable(entry); return; }
            var page = System.IO.Path.Combine(_renderDir, "sql.html");
            await File.WriteAllTextAsync(page, Renderers.BuildSqlHtml(text));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/sql.html?v={v}";
        }
        else if (CodeExtensions.Contains(ext))
        {
            var text = await ReadTextWithRetry(entry.Path);
            if (gen != _showGeneration) return;
            if (text is null) { ShowUnreadable(entry); return; }
            var page = System.IO.Path.Combine(_renderDir, "code.html");
            await File.WriteAllTextAsync(page, Renderers.BuildCodeHtml(ext, text));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/code.html?v={v}";
        }
        else if (ext == ".svg")
        {
            // Chromium renders a bare .svg at whatever size the file declares, top-left,
            // against a white page — a fixed-size drawing sits in the corner of a white
            // field. Framing it in a page of our own centres it on the document
            // background and fits it to the window (vector, so scaling costs nothing).
            var page = System.IO.Path.Combine(_renderDir, "svg.html");
            await File.WriteAllTextAsync(page, Renderers.BuildSvgHtml(FileUrl(entry), v));
            if (gen != _showGeneration) return;
            url = $"https://{Renderers.RenderHost}/svg.html?v={v}";
        }
        else
        {
            // Served through the virtual host so Chromium handles it natively
            // (PDF viewer, images, media playback, HTML with relative asset paths, etc.)
            url = FileUrl(entry);
        }

        // The watch folder (and the team folder) are trusted space, where HTML runs
        // its scripts. An HTML file from anywhere else got in by being tagged, and
        // renders as a document only: no scripts. Applies from this navigation on.
        Web.CoreWebView2.Settings.IsScriptEnabled =
            !(entry.Origin == ArtifactOrigin.External && !missing && ext is ".html" or ".htm");

        // Rendering something means the empty state is over. Set here rather than at
        // the call sites: reopening a closed tab (sidebar click, or the show command)
        // adds it directly without a Rescan, and Rescan used to be the only place
        // that revealed the WebView again — so after Close all tabs, reopening a doc
        // rendered it behind the "No artifacts yet" message.
        TxtEmpty.Visibility = Visibility.Collapsed;
        Web.Visibility = Visibility.Visible;

        TxtTitle.Text = entry.Name;
        TxtDate.Text = missing ? "missing" : entry.LastWrite.ToString("MMM d, h:mm:ss tt");
        if (_statusNote is { } note && DateTime.UtcNow - note.At < TimeSpan.FromSeconds(3)) TxtDate.Text = note.Text;
        _statusNote = null;
        Title = $"{entry.Name} — Artifact Viewer";
        _renderedPath = entry.Path;
        _renderedWrite = entry.LastWrite;
        WriteCurrentDocState(entry.Path);
        WriteTabsState();

        Web.CoreWebView2.Navigate(url);
    }

    /// <summary>
    /// The artifact couldn't be read — locked by whatever is writing it, or gone
    /// between the scan and here. Reported in the header (where "kept →" reports too)
    /// with the previous document left rendered, so the title bar and the state files
    /// keep describing what is actually on screen.
    /// </summary>
    private void ShowUnreadable(FileEntry entry) => TxtDate.Text = $"could not read {entry.Name}";

    /// <summary>
    /// The URL of the folder a file really lives in, ending in a slash: under the
    /// watch folder's host or the team folder's, or for a file outside both, a host
    /// mapped to its own folder. Always the real location, never a group it's only
    /// tagged into — so relative links and images resolve beside the file.
    /// </summary>
    private string FolderUrl(FileEntry entry)
    {
        var dir = System.IO.Path.GetDirectoryName(entry.Path) ?? "";
        string host, root;
        if (entry.Origin == ArtifactOrigin.Team && _teamDir is not null && GroupTags.IsUnder(entry.Path, _teamDir))
        {
            host = Renderers.TeamHost;
            root = _teamDir;
        }
        else if (GroupTags.IsUnder(entry.Path, _watchDir))
        {
            host = Renderers.VirtualHost;
            root = _watchDir;
        }
        else
        {
            return $"https://{ExternalHost(dir)}/";
        }
        var rel = System.IO.Path.GetRelativePath(root, dir);
        var folder = rel == "." ? "" : string.Join("/", rel.Split('\\', '/').Select(Uri.EscapeDataString)) + "/";
        return $"https://{host}/{folder}";
    }

    private string FileUrl(FileEntry entry) => FolderUrl(entry) + Uri.EscapeDataString(entry.Name);

    /// <summary>
    /// A virtual host for one outside folder, mapped the first time a file from it is
    /// shown. Named from a hash of the path, so the same folder always gets the same
    /// origin within a session and no two folders share one.
    /// </summary>
    private string ExternalHost(string dir)
    {
        if (_externalHosts.TryGetValue(dir, out var host)) return host;
        var hash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(
            System.Text.Encoding.UTF8.GetBytes(dir.ToLowerInvariant())))[..12].ToLowerInvariant();
        host = $"ext-{hash}.viewer";
        Web.CoreWebView2.SetVirtualHostNameToFolderMapping(host, dir, CoreWebView2HostResourceAccessKind.Allow);
        _externalHosts[dir] = host;
        return host;
    }

    private static async Task<bool> CopyWithRetry(string src, string dst)
    {
        for (var attempt = 0; attempt < 4; attempt++)
        {
            try
            {
                using var source = new FileStream(src, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
                using var dest = new FileStream(dst, FileMode.Create, FileAccess.Write);
                await source.CopyToAsync(dest);
                return true;
            }
            catch (IOException)
            {
                await Task.Delay(250);
            }
        }
        return false;
    }

    private static async Task<string?> ReadTextWithRetry(string path)
    {
        for (var attempt = 0; attempt < 4; attempt++)
        {
            try
            {
                using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
                using var reader = new StreamReader(stream);
                return await reader.ReadToEndAsync();
            }
            catch (IOException)
            {
                await Task.Delay(250);
            }
            catch (Exception)
            {
                return null;
            }
        }
        return null;
    }

}
