**Artifact Viewer for macOS** — signed and notarized; no Gatekeeper warnings.

**Install:** download the `.dmg`, open it, drag Artifact Viewer to Applications. Universal binary (Apple Silicon + Intel), macOS 11+.

Everything the [Windows version](https://github.com/claudecraft/claude-artifact-viewer#readme) does: drop a file in the watch folder and it renders instantly — markdown, mermaid, HTML dashboards, long SQL scripts with a jump index, notebooks, Office files, images and video. Claude Code can drive it through the same file-based control channel (`show`, `scroll-to`, `capture`, `pdf`, `copy`, `share`, `focus`).

macOS notes:

- The watch folder defaults to `~/Documents/claude_artifacts`; app data and the control channel live in `~/Library/Application Support/ArtifactViewer/`.
- A second instance with its own folder: `open -n -a "Artifact Viewer" --args --watch <dir>`.
- Updates install themselves from inside the app (you'll see a banner when one is available).

The `.app.tar.gz`, `.sig` and `latest.json` assets exist for the in-app updater — the `.dmg` is the one you want.
