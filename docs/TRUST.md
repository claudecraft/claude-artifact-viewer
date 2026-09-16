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
because Windows code-signing certificates are an ongoing cost with identity
checks that don't fit a pseudonymous free tool.) What's on offer instead of a
signature:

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

It isn't code-signed — a deliberate choice, not an oversight. Certificates are
issued against a validated publisher identity, and this project publishes under
a standalone name kept separate from its author's other accounts, so signing it
properly means establishing that publisher first rather than borrowing an
identity that isn't the project's. Since SmartScreen reputation accrues per
certificate, signing under a stopgap name would only have to be undone later.
Worth doing if downloads ever justify it. Meanwhile, SmartScreen's warning means
"rarely downloaded", not "known bad".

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

