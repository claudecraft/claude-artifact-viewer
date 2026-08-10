#!/usr/bin/env python3
"""Emit the Tauri updater manifest (latest.json) for a tagged macOS release.

Usage: make-latest-json.py <tag> <bundle-macos-dir>

The universal .app.tar.gz serves both architectures, so darwin-aarch64 and
darwin-x86_64 point at the same asset. The signature is the minisign .sig
produced by createUpdaterArtifacts, embedded verbatim.
"""
import datetime
import glob
import json
import pathlib
import sys

REPO = "claudecraft/claude-artifact-viewer"

tag, bundle_dir = sys.argv[1], sys.argv[2]
version = tag.lstrip("v")

(targz,) = glob.glob(f"{bundle_dir}/*.app.tar.gz")
sig = pathlib.Path(targz + ".sig").read_text().strip()
# GitHub replaces spaces in uploaded asset names with dots.
asset_name = pathlib.Path(targz).name.replace(" ", ".")
url = f"https://github.com/{REPO}/releases/download/{tag}/{asset_name}"

entry = {"signature": sig, "url": url}
manifest = {
    "version": version,
    "notes": f"Artifact Viewer {tag} for macOS",
    "pub_date": datetime.datetime.now(datetime.timezone.utc)
        .isoformat(timespec="seconds").replace("+00:00", "Z"),
    "platforms": {
        "darwin-aarch64": entry,
        "darwin-x86_64": entry,
    },
}
print(json.dumps(manifest, indent=2))
