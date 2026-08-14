# Artifact Viewer

**Local artifacts for Claude Code on Windows.** A small WPF + WebView2 app that
watches a folder and instantly renders any file dropped into it — so Claude Code
gets the "artifact panel" experience from the desktop app.

## Why it exists

Terminal output scrolls away. A good analysis table, a comparison, a diagram —
all of it lives exactly as long as your scrollback, and then it doesn't.

## What it renders

- **Markdown** with GitHub-style extensions, syntax-highlighted code, and
  mermaid diagrams — all offline
- **HTML** in full Chromium, so dashboards and charts work
- **PDF, SVG, images, video and audio**, natively
- **CSV/TSV** as tables, parsed in-app
- **Source and log files** with highlighting

## Finding things again

A folder of artifacts accumulates. The sidebar's search box filters by name as
you type and greps inside every file after a pause; `F3` walks the matches, and
long documents get an outline beside them.

## Driving it from Claude

A file-based control channel lets Claude show a file, scroll to a section,
search the folder, export a PDF, or screenshot the render to check its own work.

## Requirements

Windows 10 or 11 and the Edge WebView2 runtime, which is already present on
almost every machine.
