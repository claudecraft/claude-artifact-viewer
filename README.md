# Artifact Viewer

[![Latest release](https://img.shields.io/github/v/release/claudecraft/claude-artifact-viewer?label=download)](https://github.com/claudecraft/claude-artifact-viewer/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/claudecraft/claude-artifact-viewer/total)](https://github.com/claudecraft/claude-artifact-viewer/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**Local artifacts for Claude Code, on Windows and macOS.** A small app that
watches a folder and instantly renders any file dropped into it — so Claude
Code gets the "artifact panel" experience from the Claude desktop app.
(Windows: WPF + WebView2. macOS: Tauri + WebKit. Same folders, same behavior.)

### ⬇ [Download ArtifactViewer.exe](https://github.com/claudecraft/claude-artifact-viewer/releases/latest/download/ArtifactViewer.exe) (Windows) · [Download the .dmg](https://github.com/claudecraft/claude-artifact-viewer/releases) (macOS beta)

**Windows:** one file, ~63 MB, run it. The size is the bundled .NET runtime —
there is nothing to install, unzip, or configure. Windows shows *"Windows
protected your PC"* on first run because the file isn't code-signed:
**More info → Run anyway** ([why](#is-it-safe)). Prefer to build it yourself?
[Jump to the source](#build-from-source).

**macOS:** grab the `.dmg` from the newest `v2.x` release, drag to
Applications. 14 MB, signed and notarized — no warnings to click through.

![Artifact Viewer screenshot](docs/screenshot.png)

Tell Claude Code to write its outputs — reports, analyses, dashboards,
diagrams — into the watched folder and they appear in the viewer as they're
written, live-updating as Claude iterates. No more losing a great analysis
table to terminal scrollback.

## Features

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
  and numbered step. See [Long SQL scripts](#long-sql-scripts).
- **Long markdown gets an outline** *(Windows for now)* — every heading in a sticky column beside the
  document, nested by level, with the section you're currently reading kept lit
  and its parent marked behind it. Click to jump. Appears from three headings up,
  and stays out of the way otherwise: hidden on a narrow window, and absent from
  PDF exports.
- **Jupyter notebooks** (`.ipynb`) — markdown cells rendered, code cells
  highlighted, and outputs shown beneath them: stream text, `text/plain`
  results, embedded PNG/JPEG figures, HTML output, and tracebacks with the
  terminal colour codes stripped. Read-only; nothing is executed.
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
  [`find`](#claude-can-drive-the-viewer), which leaves the results in your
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
  yours. See [Ignored files](#ignored-files).
- **📌 always-on-top** pin, **📁** opens the watched folder
- **📥 Keep** — copies the current file to a configured "keep folder"
  (right-click to set it). The watch folder is a scratchpad; Keep is the
  one-way valve to your durable store (an Obsidian vault inbox, a project
  docs folder, wherever). Never overwrites — collisions get a numbered suffix.
- **👥 Team folder** *(optional)* — watch a second, shared folder alongside your
  own, so artifacts a colleague writes appear in your viewer. Its tabs get their
  own row and a ◆ badge, and they never steal the view or enter your ◀ ▶
  history. Off until you set one, and invisible until you do. See
  [Team folder](#team-folder-optional).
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
  eight commands: `capture <png-path>` screenshots the current render (Claude
  can verify the chart it just wrote actually looks right), `show <file>`
  brings an artifact on screen, `scroll-to <heading|line|text>` jumps to a
  section, a source line range, or the first text match — and flash-highlights
  what it landed on, `find <text>` searches every artifact for a phrase and
  leaves the hits in your sidebar, so you see what it found and not just what
  it decided to tell you about,
  `pdf [pdf-path]` exports the current artifact (defaults to the same name
  beside the source; never prompts), `copy [file]` clipboards an artifact's
  source, `share [--move] [file]` puts one in the
  [team folder](#team-folder-optional), and `focus [file]` raises the window —
  optionally showing a file on the way — for when the viewer is behind your
  editor. Relaunching the exe won't do this: it starts a second instance,
  deliberately, so you can watch two folders at once.
- **Live reload** — editing the shown file re-renders it; a new file
  auto-displays only if you're already viewing the latest (browsing history
  never gets interrupted)

![The viewer with the sidebar open: search box at the top, a greyed closed doc, the hover delete button, and a markdown outline beside the document](docs/examples/sidebar.png)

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

### What touches the network

Two things, both easy to avoid, and neither sends any information about you or
your files:

| What | When | Opt out |
|---|---|---|
| GitHub releases API | once per launch, to notice a new version; the exe downloads only if you click Update now | `"checkForUpdates": "false"` in `settings.json` |
| CDN libraries for Word/Excel rendering | only when you open a `.docx` or `.xlsx` | don't open those file types |

Markdown, diagrams, code highlighting, CSV, notebooks, images, PDFs and media
all render entirely offline.

### The watch folder is trusted space

HTML and notebook artifacts render in full Chromium, and the whole watch folder
is served as a **single origin** with network access. Any `.html` artifact can
therefore read every other file in that folder and send it somewhere — and
notebook `text/html` output is injected as-is.

That is the right trade for artifacts you or your assistant wrote, which is what
this is for: it's what lets a dashboard pull a charting library and a diagram
render properly. It does mean the folder should be treated as trusted space —
**don't drop `.html` or `.ipynb` files from a source you don't trust** into it,
including via drag & drop. Everything else (markdown, images, PDFs, CSV, code,
media) is inert by comparison.

Per-file origins and sandboxed notebook output would close this, at the cost of
breaking the CDN-using dashboards that are a core use case, so it stays a
documented boundary rather than a code restriction.

### Is it safe?

Fair question for an unsigned 63 MB binary from an account you've never heard of.
(The **macOS build** answers it the traditional way: Developer ID-signed and
notarized by Apple, so Gatekeeper vouches for it. The Windows build is unsigned
because Windows code-signing certificates are an ongoing cost with identity
checks that don't fit a pseudonymous free tool.) What's on offer instead of a
signature:

- **The build is public.** Every release is built from its tag by
  [the release workflow](.github/workflows/release.yml) on a GitHub-hosted
  runner, not on anybody's laptop. The log is public, so you can see exactly what
  produced the file.
- **The file is verifiable.** Each release publishes the exe's SHA-256, both in
  the release notes and as an `ArtifactViewer.exe.sha256` asset. Compare it:
  ```
  Get-FileHash ArtifactViewer.exe -Algorithm SHA256
  ```
- **The source is all here**, including the two vendored libraries in
  `assets/lib/`, kept byte-identical to their upstream downloads so you can diff
  them against the CDN copies ([notices](THIRD-PARTY-NOTICES.md)).
- **Or skip the binary entirely** and build from source below — same result.

It isn't code-signed — a deliberate choice, not an oversight. Certificates are
issued against a validated publisher identity, and this project publishes under
a standalone name kept separate from its author's other accounts, so signing it
properly means establishing that publisher first rather than borrowing an
identity that isn't the project's. Since SmartScreen reputation accrues per
certificate, signing under a stopgap name would only have to be undone later.
Worth doing if downloads ever justify it. Meanwhile, SmartScreen's warning means
"rarely downloaded", not "known bad".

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
  network calls are listed under [What touches the network](#what-touches-the-network).

**macOS is here** (in beta): a native build under [`mac/`](mac/), rewritten in
Tauri on the same rendering engine contracts — same watch folder behavior, same
control channel, same SQL view. Signed and notarized, so it installs without
warnings. Grab the `.dmg` from the latest `v2.x` release; macOS 11+, Apple
Silicon and Intel. Its folders live where a Mac expects them: the watch folder
at `~/Documents/claude_artifacts`, settings and the control channel in
`~/Library/Application Support/ArtifactViewer/`.

Four things added to the Windows build in 1.7.0 haven't been ported yet: folder
search, `F3` match stepping, the markdown outline, and the sync-litter ignore
list — along with the `find` control verb the first of those adds. Everything
else behaves the same on both. Linux is the remaining
not-done-yet, and the Tauri rewrite is most of the way there.

## Teaching Claude Code to use it

[`CLAUDE-PROMPT.md`](CLAUDE-PROMPT.md) contains a ready-to-paste section for
your `~/.claude/CLAUDE.md`. It tells Claude Code to write visual deliverables
and long analyses into the watched folder (with a short terminal summary
pointing at them) instead of dumping everything into scrollback.

## Usage examples

The pattern is always the same: you talk to Claude Code in the terminal, it
writes a file into the watched folder, and the viewer renders it instantly.
(These assume the [CLAUDE-PROMPT.md](CLAUDE-PROMPT.md) section is installed.)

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

### Finding one again

A watch folder is a scratchpad, and scratchpads accumulate. Forty artifacts in,
the thing you want is the one where you worked out the caching numbers — and you
have no idea what you called it.

`Ctrl+F` puts the cursor in the sidebar's search box. Type a phrase from the
document, not its name: the list narrows to the artifacts that contain it, each
showing the line that matched and how many times. Click one and it opens scrolled
to that line, with every occurrence highlighted and the one you're on picked out.

From there `F3` walks the rest — the next match, then the next *file* when this
one runs out, wrapping round at the end. `Shift+F3` reverses. The title bar keeps
your place (`match 2 of 3 · file 4 of 6`), so the "· 3 matches" the sidebar
promised is something you can actually get to.

![Searching the folder: results down the left with the line each one matched, and the document opened on that line with every occurrence highlighted](docs/examples/example-search.png)

A note on `Ctrl+F`: the viewer turns off Chromium's own keyboard shortcuts, so
the browser's find bar was never available here — `Ctrl+F` was a dead key until
this took it over. The trade is that an HTML artifact running its own `Ctrl+F`
handler won't see the keystroke; its on-page controls still work.

### Long markdown documents

A report long enough to be worth writing down is long enough to get lost in.
Markdown artifacts with three or more headings get an outline beside them: every
heading, nested by level, with the section you're currently reading kept lit and
its parent marked behind it. Click an entry to jump.

It reads the *rendered* document rather than the markdown source, so a `#` inside
a fenced code block isn't mistaken for a heading. The column hides itself on a
narrow window, and never appears in a PDF export.

![A markdown report with its outline: headings down the left, the current section highlighted](docs/examples/example-outline.png)

Claude can do the same on your behalf. Tell it "find the report where we
compared the caching strategies" and it runs `find caching`, gets the file list
back, and shows you the one it picked — with the rest still listed in your
sidebar, so you can overrule it if it chose wrong.

### Long SQL scripts

A migration script with twenty procedures in it is read by scanning for the next
definition, and syntax highlighting alone doesn't help with that — every batch
looks like every other batch. So `.sql` gets a view of its own:

- **Batches are banded.** Each `GO` batch alternates background, so a new
  definition is a change of colour you catch while scrolling fast, without
  reading anything.
- **A sticky header names the object.** Four hundred lines into
  `spINVOICE_REBUILD_TOTALS`, the header at the top of the window still says so
   — with the line number, for jumping to the same spot in an editor.
- **A jump index down the left** lists every `CREATE`/`ALTER`/`DROP` of a
  procedure, table, view, function, trigger or index. Where the objects share a
  naming prefix it's stripped from the entries and shown once at the top, so
  `spINVOICE_REBUILD_TOTALS` reads as `REBUILD_TOTALS` instead of wrapping
  mid-identifier.
- **Numbered steps are indexed too.** The `-- 1. validate inputs` convention
  inside a procedure becomes a nested list, so a long body is navigable by its
  own structure. Two or more numbered comments in a batch turn this on; a single
  numbered sentence doesn't.
- **Click an entry to jump**, and the target stays washed amber until you jump
  elsewhere. Meanwhile the entry for wherever you're *scrolled* stays
  highlighted, with its enclosing object marked — so the index answers "where am
  I" as well as "where can I go".

![A SQL script in the viewer: jump index down the left with numbered steps nested under each procedure, sticky header naming the current object and its line number](docs/examples/example-sql.png)

The parse blanks comments and string literals before looking for boundaries, so
a commented-out `GO` or a `CREATE TABLE` inside a dynamic-SQL string doesn't
split anything — both are in the script above, at step 3, and neither splits a
batch or adds a phantom object to the index. A script with no batches and no
definitions — an ad-hoc query — just gets ordinary highlighting, no chrome.

The script in that screenshot is
[`docs/examples/fixtures/warehouse-procs.sql`](docs/examples/fixtures/warehouse-procs.sql),
which is synthetic and committed, so the picture can be regenerated rather than
reconstructed. Its companion
[`warehouse-reports.sql`](docs/examples/fixtures/warehouse-reports.sql) is the
all-procedures case that shows prefix stripping — one script can't demonstrate
both, since the prefix common to every object in a mixed-kind script is nothing.

### Team folder *(optional)*

Point the viewer at a second folder that you and colleagues both sync — a
Dropbox or OneDrive share, a network drive — and their artifacts show up in your
viewer as they're written. There is no server, no account and no port here: it's
a folder both machines already have, which is the same idea as the watch folder,
pointed at someone else.

Click **👥** in the toolbar to choose one (right-click to change it, or stop
watching). Until you do, the button is greyed and nothing else changes — no
extra row, no Share button, no second watcher.

Once set:

- **Team artifacts get their own row**, above yours, each tab marked with a ◆.
  The row exists to keep their stream out of yours: a colleague writing a file
  never pulls the view off what you're reading, and their artifacts don't turn up
  in your ◀ ▶ history. Click a tab to read one; the arrows stay live so you can
  get back.
- **The badge travels with the file, not the row.** Pin a team artifact and it
  moves to the pinned row still wearing its ◆ — the row says what kind of tab it
  is, the badge says whose it is. It's a shape rather than only a colour, so it
  still reads if you don't see the amber.
- **🤝 Share** copies the current artifact into the team folder;
  **right-click to move it** instead, for when it was only ever for them. Same
  name overwrites, matching drag & drop — sharing a revised draft of the same
  deliverable is the common case.
- **Claude can share too**: `share [--move] [file]` through the control channel.
  It copies unless told otherwise, because an assistant asked to share something
  shouldn't quietly empty your own folder. `tabs.json` gains an `origin` field
  (`mine` / `team`), so you can also tell it to leave team artifacts alone.

A caveat worth stating plainly: a team folder is the first thing that puts files
**other people wrote** into your viewer, and it's served as a browsable origin
just like your own folder — so the note above about [trusted
space](#the-watch-folder-is-trusted-space) applies to it, with the difference
that you aren't the author. Share a folder with people you'd trust to hand you
an HTML file.

Sync clients also leave litter, which is what the [ignore
list](#ignored-files) is for.

## Ignored files

Some files in a watched folder aren't artifacts — they're byproducts of whatever
else is touching the folder. A shared folder makes conflicted copies when two
people write at once; Word and Excel leave `~$name.docx` lock files, which really
are `.docx` and really would open. These are skipped entirely: no tab, no sidebar
row, and they aren't searched.

The built-in list covers the byproducts that keep a real extension, since the
rest are already excluded by having an extension the viewer doesn't render:

| Pattern | Left behind by |
|---|---|
| `*conflicted copy*` | Dropbox |
| `*.sync-conflict-*` | Syncthing |
| `~$*` | Word / Excel |
| `.~lock.*` | LibreOffice |
| `.DS_Store`, `desktop.ini`, `Thumbs.db` | macOS / Windows |
| `*.tmp`, `*.temp`, `*.part`, `*.partial`, `*.crdownload`, `*.download` | in-progress writes and downloads |

Add your own in `settings.json`, as semicolon-separated globs — semicolons
because commas are perfectly legal in filenames:

```json
"ignore": "*.bak; draft-*; scratch-??.md"
```

`*` and `?` mean what they mean in Explorer, and patterns match the whole
filename, so `*.tmp` won't quietly swallow `notes.tmp.md`. If one of the built-in
patterns collides with a name you actually use, drop the whole list with
`"ignoreDefaults": "false"` and keep only your own.

Two conflict formats are deliberately **not** on the list. OneDrive appends the
machine name (`report-DESKTOP-A1B2C3.md`) and Google Drive appends a number
(`report (1).md`) — both are shapes people also name files, and hiding a real
artifact is a worse failure than showing a junk one. Add them yourself if your
folder produces them.

## Implementation notes

- Non-markdown files are served through a WebView2 virtual host mapped to the
  watch folder, so Chromium renders them natively and relative asset paths work.
- Markdown is rendered to a cache file (`%LOCALAPPDATA%\ArtifactViewer\render`)
  served via a second virtual host, so the page has a real origin rather than
  `NavigateToString`'s `about:blank`.
- mermaid and highlight.js are embedded as resources and unpacked into that same
  render folder at startup, then loaded as same-origin files. Vendored rather
  than CDN-loaded for three reasons: offline rendering, no network fetch racing
  a PDF export, and a release that renders the same way in five years. Note that
  mermaid's ESM entry can't be vendored as one file — it lazy-imports a
  `chunks/` tree — so the UMD build is used, which sets `globalThis.mermaid`.
  See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) to update a version.
- CSV/TSV is parsed in C# rather than in the page; it previously loaded SheetJS
  (860 KB) from a CDN to split commas.
- Closed-tab state lives in `%LOCALAPPDATA%\ArtifactViewer\closed-tabs.json`.

## License

MIT — see [LICENSE](LICENSE). Not affiliated with Anthropic; "Claude" is a
product of Anthropic, this is just a companion tool built for it (with it,
actually — Claude Code wrote this app).
