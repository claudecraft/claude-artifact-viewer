# Trust & safety

Everything here runs on your machine, from your own user folder. These are the
three questions people rightly ask about a small binary from an account they've
never heard of, answered in full. Back to the [README](../README.md).

- [Is it safe?](#is-it-safe)
- [What touches the network](#what-touches-the-network)
- [The watch folder is trusted space](#the-watch-folder-is-trusted-space)

## Is it safe?

Fair question for an unsigned 63 MB binary from an account you've never heard of.
(The **macOS build** answers it the traditional way: Developer ID-signed and
notarized by Apple, so Gatekeeper vouches for it. The Windows build is unsigned
**for now**: a code-signing application is with the
[SignPath Foundation](https://signpath.org/), whose free program signs open
source releases from a public build, and Windows will stop warning once it's
approved. This page will say so when it happens.) What's on offer in the
meantime, instead of a signature:

- **The build is public.** Every release is built from its tag by
  [the release workflow](../.github/workflows/release.yml) on a GitHub-hosted
  runner, not on anybody's laptop. The log is public, so you can see exactly what
  produced the file.
- **The file is verifiable.** Each release publishes the exe's SHA-256, both in
  the release notes and as an `ArtifactViewer.exe.sha256` asset. Compare it:
  ```
  Get-FileHash ArtifactViewer.exe -Algorithm SHA256
  ```
- **The source is all here**, including the two vendored libraries in
  `assets/lib/`, kept byte-identical to their upstream downloads so you can diff
  them against the CDN copies ([notices](../THIRD-PARTY-NOTICES.md)).
- **Or skip the binary entirely** and build from source below — same result.

Why it wasn't signed from the start: commercial certificates are issued against a
validated publisher identity, and this project publishes under a standalone name
kept separate from its author's other accounts, so signing it properly meant
establishing that publisher first rather than borrowing an identity that isn't
the project's. SignPath Foundation's program solves that the right way — the
certificate is theirs, issued to open source projects that build in public.
Until the approval lands, SmartScreen's warning means "rarely downloaded", not
"known bad".

## What touches the network

Two things, both easy to avoid, and neither sends any information about you or
your files:

| What | When | Opt out |
|---|---|---|
| GitHub releases API | once per launch, to notice a new version; the exe downloads only if you click Update now | `"checkForUpdates": "false"` in `settings.json` |
| CDN libraries for Word/Excel rendering | only when you open a `.docx` or `.xlsx` | don't open those file types |

Markdown, diagrams, code highlighting, CSV, notebooks, images, PDFs and media
all render entirely offline.

## The watch folder is trusted space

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

### Files tagged in from elsewhere

[Groups](../README.md#groups) can take in files from outside the watch folder by
tagging them: a note from a notes vault, a document from some other folder. Those
are **not** trusted space, so the boundary is drawn in code:

- **Outside HTML renders with scripts switched off.** It shows as a static page;
  nothing in it runs. The team folder is the exception: its HTML runs as it
  always has, under the [team folder caveat](GUIDE.md#team-folder-optional).
- **Each outside folder gets an origin of its own**, mapped only when a file from
  it is first shown, so relative images and links in an outside note resolve
  beside it. That origin can't read the watch folder, and with scripts off
  nothing on it could try.
- **Markdown, notebooks and everything else render as normal**, in the viewer's
  own render origin, as they do for the watch folder. One difference from a
  dashboard: a notebook's `text/html` output is still injected as-is, so a
  notebook from somewhere you don't trust deserves the same care as one dropped
  into the watch folder.

Tagging a file never moves, rewrites or deletes it. The viewer reads it to render
it and watches it for changes, and that's all.

