## New in 1.7.0

**Search the whole folder.** The sidebar has a box at the top now. It narrows
the file list by name as you type, and after a short pause it also looks *inside*
every artifact. Rows that matched on content show you the line that matched, and
clicking one opens the artifact scrolled to that line — so finding it and being
shown it are one action rather than two. `Ctrl+F` from anywhere in the app, `Esc`
clears. Files whose *name* matches come first, then the ones that only matched
inside.

**`F3` walks the rest.** Every occurrence in the open artifact is highlighted,
the current one solid, and the title bar counts your place: `match 2 of 3 · file
4 of 6`. Run off the end of a file and it opens the next artifact containing the
phrase, wrapping at the end. `Shift+F3` goes back; `Enter` and `Shift+Enter` do
the same without leaving the search box.

It greps on demand rather than keeping an index — nothing to rebuild, nothing to
go stale, and a folder of a few hundred artifacts searches faster than you can
notice.

**Claude can search too.** A new `find <text>` control-channel command returns
the matching files and line numbers *and* leaves the results in your sidebar. Ask
for "the report where we worked out the caching numbers" and you get to see what
it found, not just what it decided to tell you about.

**Markdown documents get an outline** — every heading in a sticky column beside
the page, nested by level, with the section you're reading kept lit as you
scroll. The same shape the SQL view has had since 1.3.0. Shows from three
headings up; hidden on a narrow window and in PDF exports.

**Sync litter no longer gets tabs.** Dropbox conflicted copies, Syncthing's
`.sync-conflict-` files and Word's `~$` lock files are skipped before anything
else sees them. Add your own patterns with `"ignore": "*.bak; draft-*"` in
`settings.json`.

**Show in Explorer**, on the tab right-click menu.

**Fixed:** the control channel could occasionally drop a command without a
trace — the viewer read `command.txt` before its writer had finished filling it.

**And there's a [CHANGELOG](../../blob/main/CHANGELOG.md) now** — so a release
can tell you what's in it instead of just telling you one exists.

## Download

**[ArtifactViewer.exe](#assets)** — download it and run it. That's the whole install.

Nothing to unzip, no .NET to install, nothing written outside your own user
folder. Settings live in `%LOCALAPPDATA%\ArtifactViewer\`; delete that folder and
the exe and it's gone.

### Windows will warn you the first time

The download is not code-signed, so Windows shows **"Windows protected your PC"**.
Click **More info → Run anyway**.

That warning means "we haven't seen this file often", not "this file is
dangerous" — signing certificates require a verified legal identity, which this
project doesn't have. If you'd rather not take our word for it, the exe is built
from this tag by [the release workflow](../../actions/workflows/release.yml) on a
GitHub runner, or you can clone and `dotnet run` yourself.

### Already running an older version?

**On 1.6.0 or later?** Click **Update now** in the banner and you're done —
everything below is handled for you.

On 1.5.0 or earlier, this download is a **separate copy** of the program, so
there's one step the browser won't do for you: put it where the old one lives.

1. In Artifact Viewer, the update notice has a **Show current file** button — it
   opens the folder containing the version you're running, with the file
   selected. (No notice on screen? The program is wherever you saved it, often
   `Downloads`.)
2. Close Artifact Viewer.
3. Drag this download into that folder, replacing the old `ArtifactViewer.exe`
   when Windows asks.

Two things worth knowing. If you download into the folder that already has the
old copy, your browser will name it `ArtifactViewer (1).exe` rather than
overwrite — the numbered one is the *new* one, so replace the old file with it
and delete the leftover. And if you've pinned Artifact Viewer to the taskbar or
made a desktop shortcut, that shortcut points at the old file's location, which
is why replacing in place matters: do it any other way and you'll keep launching
the old version and keep seeing the update notice.

Your settings, watched folder and tab state live in `%LOCALAPPDATA%` and carry
over untouched.

### Requirements

- Windows 10 or 11
- Microsoft Edge **WebView2 runtime** — preinstalled on Windows 11 and most
  Windows 10 machines. If it's missing, the app says so on launch and offers the
  download page.

### First run

The app watches `Documents\claude_artifacts` (created for you). Write a markdown
file into that folder and it appears instantly. To make Claude Code use it
automatically, paste the block from
[CLAUDE-PROMPT.md](../../blob/main/CLAUDE-PROMPT.md) into your `~\.claude\CLAUDE.md`.
