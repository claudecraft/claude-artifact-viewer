# Changelog

Every released version, newest first. The app checks for a new release at launch
and offers to update itself — this is the page that says what you'd be updating
to.

Entries for 1.0.0 through 1.4.0 are transcribed from their annotated git tags.
1.5.0 and 1.6.0 were tagged without notes and are reconstructed from their
commits, which is why they read a little thinner than the rest.

## 1.8.0

**Groups.** A row of chips above the tabs (All, Ungrouped, then one per group
with its open-tab count) narrows the tab row to one project's documents. A file
gets into a group two ways, and can be in several at once:

- **By folder.** A subfolder of the watch folder is a group, so anything written
  into `claude_artifacts\<project>\` joins it automatically. Relative links and
  images in a grouped document resolve beside it.
- **By tag.** Right-click a tab → *Move to …* puts it in a group **without moving
  the file**, so every link to it keeps working. *Add to group…* adds another
  group and *Remove from …* takes it out of one. Tags are kept in `.groups.json`
  in the watch folder, plain JSON that's safe to edit by hand and picked up as soon
  as it's saved.

**Tags reach outside the watch folder.** A note in your notes vault, or an
artifact in the team folder, can be tagged into a group by full path. It shows
in that group marked ↗ and live-reloads when edited. If it goes missing (an
offline drive, a rename, a delete), its tab stays in the group, greyed with its
last known path, until it's back or untagged. HTML from outside the watch and
team folders renders with **scripts switched off**: see
[TRUST.md](docs/TRUST.md#files-tagged-in-from-elsewhere).

**Moving the file itself** is still available as *Move file to …*. It's the one
that changes a path, and it never overwrites.

**For Claude:** `group [name | all | ungrouped]` switches the view.
`move [file] | <group>` tags a file into exactly that group, and the file stays
where it is. `tag` / `untag` add and remove one group, and
`move --file [file] | <group>` is the physical move. `tabs.json` entries gain
`groups` (every group, folder group first), `group` (the folder group) and
`missing`, and `origin` can now be `external`. The macOS build has all of this
too, and reads the same `.groups.json`.

**A second, separate instance.** Set `ARTIFACTVIEWER_DATA_DIR` before launching
and settings, tab state and the control channel live in that folder instead of
`%LOCALAPPDATA%\ArtifactViewer`, so a test copy can't disturb the one you use.

**Fixed: SVGs from the team folder** were looked up in your own watch folder,
and didn't render.

## 1.7.0

**Search the whole folder.** The sidebar has a box at the top. It narrows the
file list by name as you type, and after a short pause it also looks inside every
artifact. Rows that matched on content show the line they matched, and clicking
one opens the artifact scrolled to that line — so finding it and being shown it
are a single action. `Ctrl+F` from anywhere, `Esc` to clear. Files whose *name*
matches come first, then files that only matched inside.

**And step through every match**, with `F3` / `Shift+F3` (or `Enter` /
`Shift+Enter` straight from the search box). Every occurrence in the open
artifact is highlighted, the current one solid, and the title bar counts your
place: `match 2 of 3 · file 4 of 6`. Running off the end of a file opens the next
artifact containing the phrase, wrapping at the end of the results — so one key
walks every match in the folder without returning to the list.

`Ctrl+F` is newly claimed by the app. The viewer disables Chromium's keyboard
shortcuts, so the browser find bar was never reachable and `Ctrl+F` did nothing
at all in a document viewer. The cost: an HTML artifact with its own `Ctrl+F`
handler no longer receives the key, though its on-page controls still work.

Deliberately not an index: it greps on demand, skips anything over 4 MB or
without text in it, and abandons the search the moment you type another
character. A folder of a few hundred artifacts searches faster than you can
notice.

**Claude can search too**, with a new `find <text>` command. It returns the
matching files and their line numbers, *and* leaves the results in your sidebar —
so when you ask for "the report where we worked out the caching numbers", you can
see what it found and not just what it decided to tell you about. It doesn't
steal the keyboard on the way.

**Markdown documents get an outline.** The counterpart to the SQL jump index,
and deliberately the same shape: a sticky column of every heading, nested by
level, with the entry for wherever you're scrolled staying lit and its parent
section marked behind it. Appears from three headings up — a title plus one
section is a list you can already see — and hides itself on a narrow window and
in PDF export. Headings inside fenced code blocks aren't headings, which is why
it reads the rendered document rather than the markdown source.

**Sync litter is ignored.** Dropbox conflicted copies, Syncthing's
`.sync-conflict-` files and Word's `~$` lock files no longer get tabs — they're
skipped before anything else sees them, so they don't appear in the sidebar or
turn up in searches either. Noted as missing when the team folder shipped in
1.4.0. Add your own patterns with `"ignore": "*.bak; draft-*"` in `settings.json`,
or turn the built-in list off with `"ignoreDefaults": "false"`. OneDrive and
Google Drive conflict names are deliberately left alone — both look like names
people genuinely use, and hiding a real artifact is the worse mistake.

**Show in Explorer** on the tab right-click menu, for when the next thing you
want to do with an artifact is something the viewer doesn't do.

**Fixed: the control channel could silently drop a command.** The file watcher
fires as soon as `command.txt` appears, which can be a moment before the writer
has flushed anything into it — so the viewer would read an empty file, delete it,
and carry on. The command simply never happened, and no result was written, which
under the write-then-read-the-result contract is indistinguishable from a hang.
Intermittent and invisible, which is how it lasted this long. The reader now
waits for content to arrive before concluding there isn't any.

**This file exists now.** Releases before this one told you a new version was
available without telling you what was in it.

## 1.6.0

**The app updates itself.** The new-version banner gained an **Update now**
button: it downloads the release, verifies it against the published SHA-256,
swaps the exe in place and restarts. Settings, tabs and taskbar pins all survive,
because the file's path never changes, and there's no SmartScreen warning because
the app fetches the download itself rather than handing you to a browser. Falls
back to the manual replace if the download doesn't verify or the exe's folder
isn't writable.

The update *check* moved from once a day to once per launch. It still sends
nothing but a User-Agent, and `"checkForUpdates": "false"` still turns it off.

## 1.5.0

**`scroll-to` learned to find things.** As well as headings and anchor ids, it
takes a source line number or range on code and log artifacts (`scroll-to
355-367`), and failing that, any text in the render. Whatever it lands on is
briefly highlighted, so you can see where it put you instead of guessing from the
scroll position.

The README now states accurately why the download isn't code-signed, rather than
implying it's an oversight.

## 1.4.0

- **Team folder** (optional): watch a second, shared folder alongside your own —
  a Dropbox or OneDrive share, a network drive — so artifacts a colleague writes
  appear in your viewer. Their tabs get their own row and a diamond badge, and
  they never steal the view or enter your back/forward navigation. Off until you
  set one with the team button, and until then nothing changes.
- **Share**: copies the current artifact into the team folder; right-click moves
  it instead. Also available to Claude Code as `share [--move] [file]`, which
  copies unless told otherwise. `tabs.json` now carries an `origin` field, so an
  assistant can tell a colleague's artifact from your own and leave it alone.
- PowerShell, `.bat` and `.cmd` files now actually highlight. The mapping was
  there but the vendored highlight.js "common" bundle ships neither grammar, so
  they had been rendering as plain text while the README advertised otherwise.
- The README states the trust model: the watch folder is served as one origin
  with network access, so an HTML artifact can read every other file in it — fine
  for artifacts you wrote, worth knowing before you drop in someone else's.
- The SQL view has a screenshot, taken from a synthetic script committed under
  `docs/examples/fixtures` so it can be regenerated rather than reconstructed.

Known gap at the time: no ignore list for sync litter — conflicted copies and
`.DS_Store` in a team folder got tabs like anything else. Fixed in 1.7.0.

## 1.3.0

- SQL scripts get a view built for scanning: batches split on `GO` with
  alternating backgrounds, a sticky header naming the object you are inside, and
  a left-hand jump index of every definition plus any `-- 1.` numbered steps.
  Shared naming prefixes are stripped from index entries; the entry for wherever
  you are scrolled stays highlighted, and a clicked target stays washed amber. An
  ad-hoc query with no batches renders plainly, as before.
- The selected file in the sidebar is now visibly selected rather than a shade
  off the background.

## 1.2.0

- `.json` and `.txt` render on the app's own dark page, highlighted, instead of
  falling through to Chromium's unstyled white plain-text view.
- The sidebar runs from the toolbar to the bottom of the window; the tab strips
  sit beside it rather than above it.
- The version is back in step with the release tag, so an up-to-date install
  stops showing the update notice.

## 1.1.0

Pinned tabs in their own row, Close other/all tabs, Jupyter notebook rendering,
zoom, and a once-a-day update notice.

Fixes: keyboard shortcuts stopped working after the first artifact rendered;
reopening a doc when no tabs were open rendered it behind the empty-state
message; pointing the app at another folder discarded closed-tab state elsewhere.

## 1.0.0

First tagged release. Single-file self-contained download, PDF export from the
tab menu, offline markdown/diagram/code rendering, and a control channel Claude
Code can drive.
