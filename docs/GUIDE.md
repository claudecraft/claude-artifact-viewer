# The guide

The longer walkthroughs: what the viewer does once a folder has forty
artifacts in it, and how it's put together. Back to the [README](../README.md).

- [Finding one again](#finding-one-again)
- [Long markdown documents](#long-markdown-documents)
- [Long SQL scripts](#long-sql-scripts)
- [Groups without moving files](#groups-without-moving-files)
- [Team folder (optional)](#team-folder-optional)
- [Ignored files](#ignored-files)
- [Implementation notes](#implementation-notes)

## Finding one again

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

![Searching the folder: results down the left with the line each one matched, and the document opened on that line with every occurrence highlighted](examples/example-search.png)

A note on `Ctrl+F`: the viewer turns off Chromium's own keyboard shortcuts, so
the browser's find bar was never available here — `Ctrl+F` was a dead key until
this took it over. The trade is that an HTML artifact running its own `Ctrl+F`
handler won't see the keystroke; its on-page controls still work.

## Long markdown documents

A report long enough to be worth writing down is long enough to get lost in.
Markdown artifacts with three or more headings get an outline beside them: every
heading, nested by level, with the section you're currently reading kept lit and
its parent marked behind it. Click an entry to jump.

It reads the *rendered* document rather than the markdown source, so a `#` inside
a fenced code block isn't mistaken for a heading. The column hides itself on a
narrow window, and never appears in a PDF export.

![A markdown report with its outline: headings down the left, the current section highlighted](examples/example-outline.png)

Claude can do the same on your behalf. Tell it "find the report where we
compared the caching strategies" and it runs `find caching`, gets the file list
back, and shows you the one it picked — with the rest still listed in your
sidebar, so you can overrule it if it chose wrong.

## Long SQL scripts

A migration script with twenty procedures in it is read by scanning for the next
definition, and syntax highlighting alone doesn't help with that — every batch
looks like every other batch. So `.sql` gets a view of its own:

- **Batches are banded.** Each `GO` batch alternates background, so a new
  definition is a change of color you catch while scrolling fast, without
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

![A SQL script in the viewer: jump index down the left with numbered steps nested under each procedure, sticky header naming the current object and its line number](examples/example-sql.png)

The parse blanks comments and string literals before looking for boundaries, so
a commented-out `GO` or a `CREATE TABLE` inside a dynamic-SQL string doesn't
split anything — both are in the script above, at step 3, and neither splits a
batch or adds a phantom object to the index. A script with no batches and no
definitions — an ad-hoc query — just gets ordinary highlighting, no chrome.

The script in that screenshot is
[`docs/examples/fixtures/warehouse-procs.sql`](examples/fixtures/warehouse-procs.sql),
which is synthetic and committed, so the picture can be regenerated rather than
reconstructed. Its companion
[`warehouse-reports.sql`](examples/fixtures/warehouse-reports.sql) is the
all-procedures case that shows prefix stripping — one script can't demonstrate
both, since the prefix common to every object in a mixed-kind script is nothing.

## Groups without moving files

*Windows only for now.*

The first version of groups had one mechanism: a group was a subfolder, and
filing a tab meant moving its file there. That's still how new work is best
filed. Claude writes `claude_artifacts\q3-review\findings.md` and it's in
`q3-review` with no further step. It falls down for anything that already
exists, though. Moving a file changes its path, and a path is what every link to
it holds: a notes vault that links to `claude_artifacts\findings.md` by full path
breaks the moment the file is filed away. It also meant a file could only be in
one group, and nothing outside the watch folder could be in a group at all.

So *Move to …* now **tags** instead. The file stays put and `.groups.json`
records the membership (format in the [README](../README.md#groups)). In
practice:

- **Filing an existing tab** is right-click → *Move to q3-review*. Nothing on
  disk moves, so nothing linking to it breaks. *Add to group…* puts it in another
  group as well; *Remove from q3-review* takes it out of one.
- **A file in a group's folder is in that group however it's tagged.** The menu
  marks that group *(folder)* and offers no *Remove from* for it, because
  only *Move file to …* can take it out, and that changes the path.
- **Bringing in a file from outside**, such as the planning note in your vault
  that this project keeps referring to, is a job for Claude:
  `move C:\notes\Projects.md | q3-review`. It turns up in the group marked ↗,
  re-renders when you edit it in your notes app, and is never offered for
  deletion. Its relative images resolve beside it, in its own folder. HTML from
  outside renders with scripts off ([why](TRUST.md#files-tagged-in-from-elsewhere)).
- **A team artifact can be tagged too.** The tag lives in *your* `.groups.json`,
  so colleagues don't see your grouping. While its group is showing, it moves
  from the team row into the main row, so it's never on screen twice.
- **When an outside file disappears** (a network drive offline, the file renamed
  or deleted), its tab stays in the group, greyed and struck through. Opening it
  says where it was last seen. It comes back by itself when the file does.
  Remove it from the group if it's gone for good. Renames *inside* the watch
  folder are followed, folders included. Renames outside it can't be told apart
  from an editor's save-by-rename, so they aren't followed.
- **Each outside file is watched individually**, up to 50. Past that they still
  show and still refresh whenever anything else triggers a rescan, just not on
  their own; the `tag`/`move` result says when a file is over the cap.

## Team folder *(optional)*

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
  is, the badge says whose it is. It's a shape rather than only a color, so it
  still reads if you don't see the amber.
- **🤝 Share** copies the current artifact into the team folder;
  **right-click to move it** instead, for when it was only ever for them. Same
  name overwrites, matching drag & drop — sharing a revised draft of the same
  deliverable is the common case.
- **Claude can share too**: `share [--move] [file]` through the control channel.
  It copies unless told otherwise, because an assistant asked to share something
  shouldn't quietly empty your own folder. `tabs.json` gains an `origin` field
  (`mine` / `team`, or `external` for a file tagged in from elsewhere), so you
  can also tell it to leave team artifacts alone.

A caveat worth stating plainly: a team folder is the first thing that puts files
**other people wrote** into your viewer, and it's served as a browsable origin
just like your own folder — so the note above about [trusted
space](TRUST.md#the-watch-folder-is-trusted-space) applies to it, with the difference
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
  See [THIRD-PARTY-NOTICES.md](../THIRD-PARTY-NOTICES.md) to update a version.
- CSV/TSV is parsed in C# rather than in the page; it previously loaded SheetJS
  (860 KB) from a CDN to split commas.
- Closed-tab state lives in `%LOCALAPPDATA%\ArtifactViewer\closed-tabs.json`.
- Group tags live in `.groups.json` in the watch folder rather than beside the
  settings, so they travel with the folder. The viewer writes it atomically
  (temp file, then replace), re-reads it whenever its text changes, and skips it
  in every scan whatever the ignore settings say.
- Setting `ARTIFACTVIEWER_DATA_DIR` before launch moves everything that would go
  in `%LOCALAPPDATA%\ArtifactViewer` (settings, tab state, the render cache,
  the WebView2 profile and the control channel) to that folder. Pass a folder as
  the launch argument as well and you have a second instance that shares nothing
  with the first, which is how to try a build without disturbing the copy you
  use every day.

