# Artifact Viewer

[![Latest release](https://img.shields.io/github/v/release/claudecraft/claude-artifact-viewer?label=download)](https://github.com/claudecraft/claude-artifact-viewer/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/claudecraft/claude-artifact-viewer/total)](https://github.com/claudecraft/claude-artifact-viewer/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**Local artifacts for Claude Code, on Windows and macOS.** A small app that
watches a folder and instantly renders any file dropped into it — so Claude
Code gets the "artifact panel" experience from the Claude desktop app.

### ⬇ [Download ArtifactViewer.exe](https://github.com/claudecraft/claude-artifact-viewer/releases/latest/download/ArtifactViewer.exe) (Windows) · [Download the .dmg](https://github.com/claudecraft/claude-artifact-viewer/releases) (macOS beta)

![Artifact Viewer screenshot](docs/screenshot.png)

[![Watch the walkthrough (1:44)](docs/walkthrough-poster.png)](https://www.youtube.com/watch?v=BnmoDd3d4co)

▶ **[Watch the walkthrough](https://www.youtube.com/watch?v=BnmoDd3d4co)** (1:44, with captions)

- [Origin story](#origin-story)
- [Quick explainer](#quick-explainer)
- [Quick start](#quick-start)
- [Usage examples](#usage-examples)
- [Features](#features)
- [Getting started](#getting-started) — requirements, building from source, choosing the folder
- [Scope, and non-goals](#scope-and-non-goals)
- [Trust & safety](docs/TRUST.md) — is it safe, what touches the network, why the folder is trusted space
- [The guide](docs/GUIDE.md) — search, outlines, SQL scripts, team folders, ignored files, how it's built
- [License](#license)

## Origin story

For most of my career I've used GUIs, Visual Studio and VS Code among them, so
moving to a CLI tool like Claude Code was a change for me. Anthropic did a great
job with Claude Code, but I missed artifacts from Claude Desktop. Two other
things caused friction too: scrolling back up the terminal to find an analysis
table Claude had written, and switching to Explorer or Finder to locate the
files an LLM had just created so I could look at them. So Artifact Viewer was
born.

## Quick explainer

Artifact Viewer is a companion tool for Claude Code (and other LLM agents) for
viewing and managing the files they produce. It has a multi-tab interface and
renders most common file types — the full list is under [Features](#features).

The design focus was a shared space that people and LLMs can both work in.
Some features are for the human, like drag and drop; others, the control verbs
such as `show`, `focus`, `find` and `scroll-to`, are for the model. Drag a file
in and tell your assistant "look at this doc". For the record, the viewer isn't
aware of LLMs at all: communication is one way, from you or the model to the
viewer. It uses a file watcher to notice new and updated files in the watch
folder, whatever wrote them.

## Quick start

My goal was for people to be up and running in a couple of minutes, so there
are ready-made executables for Windows and macOS.

1. **Download** the file for your machine from the links at the top.
   - **Windows:** one file, ~63 MB, run it. The size is the bundled .NET
     runtime — nothing to install, unzip or configure. Windows shows *"Windows
     protected your PC"* on first run because the file isn't code-signed yet:
     **More info → Run anyway**. A code-signing application is with the
     [SignPath Foundation](https://signpath.org/) and the warning goes away
     once it's approved; until then, [here's how to check the file yourself](docs/TRUST.md#is-it-safe).
   - **macOS:** grab the `.dmg` from the newest `v2.x` release and drag it to
     Applications. 14 MB, signed and notarized, no warnings.
2. **Teach Claude Code about it.** Copy the contents of
   [`CLAUDE-PROMPT.md`](CLAUDE-PROMPT.md) into your global instructions file
   (or the equivalent prompt file for another agent):
   - Windows: `%USERPROFILE%\.claude\CLAUDE.md`
   - macOS / Linux: `~/.claude/CLAUDE.md`

   It tells Claude Code to write visual deliverables and long analyses into the
   watched folder, with a short terminal summary pointing at them, instead of
   dumping everything into scrollback.
3. **Launch the viewer, then launch Claude Code.** By default the viewer watches
   `Documents\claude_artifacts` (created for you). Ask Claude for a report or a
   chart and it appears in a tab as it's written.

If you'd rather not run an unsigned binary, read [Trust & safety](docs/TRUST.md),
or pull the repo and [build it yourself](#build-from-source) — same result.

## Usage examples

The pattern is always the same: you talk to Claude Code in the terminal, it
writes a file into the watched folder, and the viewer renders it instantly.
(These assume the [`CLAUDE-PROMPT.md`](CLAUDE-PROMPT.md) section from [Quick start](#quick-start) is installed.)

![Claude Code on the left, the rendered analysis in the viewer on the right](docs/examples/hero-splitscreen.png)

**A long analysis that would drown in scrollback**

> "Compare the three caching strategies we discussed and recommend one."

Claude writes `caching-comparison.md` — full tables, trade-offs, code samples —
and the terminal gets a two-line summary plus *"full analysis in the viewer:
caching-comparison.md"*. Nothing lost to scrollback.

![Analysis rendered in the viewer](docs/examples/example-analysis.png)

**An interactive dashboard**

> "Show me the test-suite timings from this run as a dashboard."

Claude writes `test-timings.html`; it opens as a new tab with a real chart —
full Chromium, so JavaScript and CDN chart libraries just work.

![Dashboard rendered in the viewer](docs/examples/example-dashboard.png)

**Architecture diagrams**

> "Draw the request flow of this service as a diagram."

Claude writes `request-flow.md` with a ```mermaid fence — rendered as an
actual diagram, not ASCII art in the terminal.

![Mermaid diagram rendered in the viewer](docs/examples/example-diagram.png)

**Iterating on one deliverable**

> "Good, but move the auth section up and add a risks table."

Claude overwrites `caching-comparison.md` and the open tab live-updates in
place. One deliverable, one tab, however many revisions.

![The same tab after a live update, now showing Rev 2](docs/examples/example-live-update.png)

**No Claude required**

The viewer renders anything that lands in the folder from any source — save a
PDF from your browser there, `curl -o` an API response, drop in a screenshot.
If it appears in the folder, it gets a tab.

![A JSON API response dropped into the folder, highlighted on the app's own page](docs/examples/example-any-file.png)

There's more once the folder fills up — searching every artifact, outlines for
long reports, a dedicated view for SQL scripts, and a shared team folder. Those
are in [the guide](docs/GUIDE.md).

## Features

Tell Claude Code to write its outputs — reports, analyses, dashboards,
diagrams — into the watched folder and they appear in the viewer as they're
written, live-updating as Claude iterates. Windows is WPF + WebView2; macOS is
Tauri + WebKit; same folders, same behavior.

- **Watches a folder** — new and changed files appear instantly (debounced,
  retries on locked files)
- **Renders** markdown (GitHub-style via Markdig, syntax-highlighted code
  blocks, ```mermaid diagrams), HTML (full Chromium, JS included), PDF, SVG,
  images (png/jpg/gif/webp/bmp/ico/avif), **video/audio**
  (mp4/webm/mp3/wav), **Word (.docx) and Excel (.xlsx)** via
  docx-preview/SheetJS (CDN-based, no Office install needed; multi-sheet
  workbooks get sheet tabs), **CSV/TSV** as tables (RFC 4180 parsing, so quoted
  fields containing commas and newlines survive), and **source/config/data/log
  files** (.py .js .ts .cs .sql .yaml .json .txt .log .ps1 and ~20 more) with
  syntax highlighting
- **SQL scripts** (`.sql`) get a view of their own — batches banded, a sticky
  header naming the object you're inside, and a jump index of every definition
  and numbered step. See [Long SQL scripts](docs/GUIDE.md#long-sql-scripts).
- **Long markdown gets an outline** *(Windows for now)* — every heading in a sticky column beside the
  document, nested by level, with the section you're currently reading kept lit
  and its parent marked behind it. Click to jump. Appears from three headings up,
  and stays out of the way otherwise: hidden on a narrow window, and absent from
  PDF exports.
- **Jupyter notebooks** (`.ipynb`) — markdown cells rendered, code cells
  highlighted, and outputs shown beneath them: stream text, `text/plain`
  results, embedded PNG/JPEG figures, HTML output, and tracebacks with the
  terminal color codes stripped. Read-only; nothing is executed.
- **Works offline** — mermaid and highlight.js are bundled into the exe, not
  fetched from a CDN, so markdown, diagrams and code render on a plane and a
  release renders identically forever. Only Word/Excel reach the network.
- **Zoom** — `Ctrl +` / `Ctrl -` / `Ctrl 0`, persisted between sessions and
  reapplied as you move between artifacts.
- **Self-updating** — checks GitHub for a newer release at launch and shows a
  dismissible banner; **Update now** downloads the new exe, verifies it against
  the published SHA-256, swaps it in place and restarts — settings, tabs and
  taskbar pins all survive, and there's no SmartScreen warning on the way. The
  check sends nothing but a User-Agent; turn it off with
  `"checkForUpdates": "false"` in `settings.json`. Manual replacement keeps
  working if you'd rather (or if the exe's folder isn't writable).
- **Tabs** — one per file, ordered oldest → newest; hover for a ✕ that hides
  the tab without touching the file. Closed state persists across restarts;
  a closed file reopens automatically if it's rewritten. Right-click for
  **Close other tabs** / **Close all tabs**.
- **Pinned tabs** — right-click → *Pin tab* moves an artifact to its own row
  above the others, VS-style. A pinned tab keeps its place when new artifacts
  arrive, survives *Close all tabs*, and persists across restarts. The row is
  hidden until something is pinned.
- **◀ ▶ arrows** (also `Alt+Left` / `Alt+Right`) step through files by date;
  the title bar shows the current file, its timestamp, and position (`3 / 7`)
- **☰ sidebar** — full file list with timestamps; closed docs appear greyed
  and click to reopen; hover a row for a 🗑 that deletes the file (to the
  Recycle Bin)
- **Search the whole folder** (`Ctrl+F`, Windows for now) — the box at the top of the sidebar
  narrows the list by filename as you type, and after a short pause it also looks
  *inside* every artifact. Matching rows show the line that matched; clicking one
  opens the artifact scrolled to that line. Files named like the query come
  first, then files that only matched on their contents. `Esc` clears, `↓` moves
  into the list. Claude can drive it with
  [`find`](#features), which leaves the results in your
  sidebar rather than just reporting them.
- **Step through every match** (`F3` / `Shift+F3`, or `Enter` / `Shift+Enter`
  from the search box; Windows for now) — every occurrence in the open artifact is highlighted,
  the current one solid, and the title bar counts your place: `match 2 of 3 ·
  file 4 of 6`. Run off the end of a file and it opens the next artifact that
  contains the phrase, wrapping round at the end of the results. So one key walks
  every match in the folder without going back to the list.
- **Sync litter is ignored** *(Windows for now)* — a shared folder makes conflicted copies of its
  own accord, and Office leaves `~$` lock files behind. Those don't get tabs.
  Add your own patterns with `"ignore": "*.bak; draft-*"` in `settings.json`
  (semicolons, because commas are legal in filenames), or turn the built-in list
  off with `"ignoreDefaults": "false"` if one of them is a real filename of
  yours. See [Ignored files](docs/GUIDE.md#ignored-files).
- **📌 always-on-top** pin, **📁** opens the watched folder
- **📥 Keep** — copies the current file to a configured "keep folder"
  (right-click to set it). The watch folder is a scratchpad; Keep is the
  one-way valve to your durable store (an Obsidian vault inbox, a project
  docs folder, wherever). Never overwrites — collisions get a numbered suffix.
- **👥 Team folder** *(optional)* — watch a second, shared folder alongside your
  own, so artifacts a colleague writes appear in your viewer. Its tabs get their
  own row and a ◆ badge, and they never steal the view or enter your ◀ ▶
  history. Off until you set one, and invisible until you do. See
  [Team folder](docs/GUIDE.md#team-folder-optional).
- **Drag & drop** — drop files anywhere on the window to copy them into the
  watched folder and display them (name collision = overwrite, i.e. update)
- **Claude can see what you see** — the viewer writes the currently displayed
  file's path to `%LOCALAPPDATA%\ArtifactViewer\current.txt` and the full tab
  list to `tabs.json`, so telling Claude Code "look at the current doc" or
  "copy all open tabs somewhere" just works (the included
  [CLAUDE-PROMPT.md](CLAUDE-PROMPT.md) teaches it the conventions)
- **Copy to clipboard** — right-click a tab → *Copy contents*. Puts the artifact's
  **source** on the clipboard, not the render, so a script or a table pastes straight
  into SSMS, an editor or an email. Images offer *Copy image* and copy the bitmap
  instead; `.pdf`, Office files and media grey the item out. The status line reports
  what landed (`copied 471 lines → clipboard`).
- **Export to PDF** — right-click a tab → *Export to PDF…*. Prints the live
  render through a print stylesheet (light page, repeating table headers, page
  numbers in the footer), so what you hand someone matches what you were
  looking at. No Python, no LaTeX, no pandoc — the viewer already hosts the
  Chromium that does the printing. Skipped for artifacts where it's meaningless
  (`.pdf`, audio, video).
- **Claude can drive the viewer** — a file-based control channel
  (`%LOCALAPPDATA%\ArtifactViewer\command.txt` → `command-result.txt`) with
  twelve commands: `capture <png-path>` screenshots the current render (Claude
  can verify the chart it just wrote actually looks right), `show <file>`
  brings an artifact on screen, `scroll-to <heading|line|text>` jumps to a
  section, a source line range, or the first text match — and flash-highlights
  what it landed on, `find <text>` searches every artifact for a phrase and
  leaves the hits in your sidebar, so you see what it found and not just what
  it decided to tell you about,
  `pdf [pdf-path]` exports the current artifact (defaults to the same name
  beside the source; never prompts), `copy [file]` clipboards an artifact's
  source, `share [--move] [file]` puts one in the
  [team folder](docs/GUIDE.md#team-folder-optional), `group [name]` switches the tab row to one
  [group](#groups), `move [file] | <group>` puts an artifact in one without
  moving the file (`tag` / `untag` add and remove one more; `move --file`
  moves the file itself), and
  `focus [file]` raises the window —
  optionally showing a file on the way — for when the viewer is behind your
  editor. Relaunching the exe won't do this: it starts a second instance,
  deliberately, so you can watch two folders at once.
- **Live reload** — editing the shown file re-renders it; a new file
  auto-displays only if you're already viewing the latest (browsing history
  never gets interrupted)

![The viewer with the sidebar open: search box at the top, a greyed closed doc, the hover delete button, and a markdown outline beside the document](docs/examples/sidebar.png)

### Groups

A group is a set of tabs you can switch to as a unit — one project's documents.
Once one exists, a row of chips appears above the tabs (All, Ungrouped, then one
per group with its open-tab count) and picking one narrows the tab row to that
group.

A file gets into a group two ways, and can be in several groups at once:

- **By folder.** A subfolder of the watch folder is a group. Anything written
  into `claude_artifacts\<project>\` joins it automatically, so Claude can file
  a deliverable just by choosing where it writes.
- **By tag.** Right-click a tab → *Move to …* puts it in a group **without moving
  the file**: its path stays the same, so notes and documents that link to it by
  full path keep working. A tagged file can also be in more groups (*Add to
  group…*) and comes out of one with *Remove from &lt;group&gt;*.

Tags can take in files from **anywhere**, not just the watch folder: a note in
your notes vault, or an artifact in the team folder. Claude does this with
`move C:\notes\Projects.md | planning`. An outside file shows in its groups'
views and in All, marked ↗, live-reloads when it's edited, and never gets a
delete button. If it goes missing (offline drive, renamed, deleted), its tab
stays in the group, greyed out with its last known path, until it comes back or
you remove it. Outside HTML renders with its scripts switched off: see
[TRUST.md](docs/TRUST.md#the-watch-folder-is-trusted-space).

- **Moving the file itself** is still there as *Move file to …* (only for
  your own files in the watch folder). It's the one that changes the path, so
  it's the one that breaks links. It never overwrites: if a file of that name
  is already there, nothing moves.
- **Folder membership is the file's location**, so the only way out of a folder
  group is *Move file to …*. The menu says which of a tab's groups come from its
  folder, and offers no *Remove from* for that one.
- **A tag and a folder with the same name are the same group** (case doesn't
  matter). Group names follow folder-name rules, and `all`, `ungrouped` and `*`
  are reserved.
- **A new artifact still comes on screen**, switching the view to its group
  rather than arriving out of sight.
- **The sidebar lists everything**, each row showing its groups, so search and
  the file list work across all of them.
- **One folder level only.** Deeper folders and dot-folders aren't scanned,
  which is where an HTML artifact's images belong (`.assets\`). A file down
  there can still be tagged into a group.

Tags live in `.groups.json` in the watch folder. It's plain JSON, safe to edit by
hand, and picked up as soon as it's saved:

```json
{
  "version": 1,
  "tags": {
    "api-latency-report.md": ["api-latency", "q3-review"],
    "video-lab/reel-notes.md": ["q3-review"],
    "C:\\notes\\Projects.md": ["planning"]
  }
}
```

Keys are paths relative to the watch folder (forward slashes) for files inside
it, so the folder can be moved, and absolute paths for anything else. The
viewer keeps it current as files are renamed inside the watch folder, and drops
entries for files deleted from it. It doesn't follow renames outside the watch
folder: those entries go grey instead.

![The group switcher above the tab row with the api-latency group selected, showing its three tabs; the sidebar lists every artifact with its group](docs/examples/example-groups.png)

## Getting started

### Requirements

**Windows:** Windows 10 or 11, plus the Microsoft Edge **WebView2 runtime** —
preinstalled on Windows 11 and most Windows 10 machines. If it's missing, the
app says so on launch and offers the download page rather than failing
silently. Nothing is written outside your own user folder: settings live in
`%LOCALAPPDATA%\ArtifactViewer\`, and deleting that folder plus the exe removes
every trace. No registry keys, no installer, no services.

**macOS** (beta): macOS 11 or later, Apple Silicon or Intel. Download the
`.dmg` from the [latest v2 release](https://github.com/claudecraft/claude-artifact-viewer/releases),
drag to Applications — it's signed and notarized, so there's nothing to click
through. Settings and state live in `~/Library/Application Support/ArtifactViewer/`;
removing that folder and the app removes every trace.

### Build from source

Requirements: Windows 10/11, [.NET 10 SDK](https://dotnet.microsoft.com/download),
WebView2 runtime.

```
git clone https://github.com/claudecraft/claude-artifact-viewer
cd claude-artifact-viewer
dotnet run
```

To produce the same single-file exe the releases ship (settings are in the
csproj, so no extra switches):

```
dotnet publish -c Release -r win-x64
```

By default it watches `Documents\claude_artifacts` (created automatically).
The watched folder is a setting: **right-click the 📁 button** to change it
(persisted in `%LOCALAPPDATA%\ArtifactViewer\settings.json`). If the configured
folder no longer exists at startup, a folder picker appears (cancel falls back
to the default). A command-line argument overrides the setting for that launch
without persisting:

```
ArtifactViewer.exe C:\some\folder
```

Pass a **file** instead and it watches that file's folder and opens it selected:

```
ArtifactViewer.exe C:\some\folder\report.md
```

Each launch is its own instance — two folders side by side is supported, so
running the exe again won't raise an existing window (use the `focus` command
for that).

## Scope, and non-goals

One job: **render what Claude just wrote, immediately.** Feature requests get
weighed against that sentence, and things that don't serve it are declined —
not because they're bad ideas, but because the tool stays useful by staying small.

In scope, and welcome: anything that helps you *read* an artifact. Find-in-page,
an outline for long documents, search across artifacts, a light theme, better
print output, more file types, nicer navigation.

Deliberately not planned:

- **Editing.** No saving, no inline changes. Claude writes the file, your editor
  edits it, this renders it. An editor here would be a worse version of both.
- **Cloud sync, accounts, sharing.** Everything is a local folder on your machine.
  That's the point, not a limitation waiting to be lifted.
- **Plugins or an extension API.** They'd trade the small self-contained binary
  for a support surface one person can't maintain.
- **Becoming an IDE.** No terminal, no git integration, no project tree.
- **An Office suite.** `.docx`/`.xlsx` rendering is a convenience for files you
  drop in, not a feature line to develop.
- **Telemetry or analytics.** Nothing is collected, and nothing will be. The only
  network calls are listed under [What touches the network](docs/TRUST.md#what-touches-the-network).

**macOS is here** (in beta): a native build under [`mac/`](mac/), rewritten in
Tauri on the same rendering engine contracts — same watch folder behavior, same
control channel, same SQL view. Signed and notarized, so it installs without
warnings. Grab the `.dmg` from the latest `v2.x` release; macOS 11+, Apple
Silicon and Intel. Its folders live where a Mac expects them: the watch folder
at `~/Documents/claude_artifacts`, settings and the control channel in
`~/Library/Application Support/ArtifactViewer/`.

It has everything the Windows build has, 1.7.0 and 1.8.0 included: folder
search with match stepping (`⌘F`, then `⌘G` / `⌘⇧G` where Windows uses `F3`),
the markdown outline, the sync-litter ignore list, and groups, along with the
`find`, `group`, `move`, `tag` and `untag` control verbs. Both builds read the
same `.groups.json`, so a watch folder means the same thing to either. Linux is the remaining
not-done-yet, and the Tauri rewrite is most of the way there.

## License

MIT — see [LICENSE](LICENSE). Not affiliated with Anthropic; "Claude" is a
product of Anthropic, this is just a companion tool built for it (with it,
actually — Claude Code wrote this app).
