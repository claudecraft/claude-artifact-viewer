#!/bin/zsh
# Local release build: signed, notarized, stapled, verified.
#
# Prerequisites (already on this machine):
#   - keychain: your "Developer ID Application: NAME (TEAMID)" identity.
#     Not written down here: this file is public, and the identity string is
#     your legal name. `security find-identity -v -p codesigning` lists it.
#   - notarytool keychain profile: artifact-viewer-notary
#   - updater key: ~/.tauri/artifact-viewer-updater.key  (BACK THIS UP —
#     losing it means shipped apps can never auto-update again)
#
# CI does the same via .github/workflows/release.yml with repo secrets.
set -e
cd "$(dirname "$0")/.."

# Supplied by the environment rather than hardcoded, so a public repo doesn't
# carry the maintainer's legal name. Fails loudly rather than building unsigned.
: "${APPLE_SIGNING_IDENTITY:?export APPLE_SIGNING_IDENTITY=\"Developer ID Application: NAME (TEAMID)\" first — see 'security find-identity -v -p codesigning'}"
# NB: must be TAURI_SIGNING_PRIVATE_KEY (it accepts a path); the _PATH
# variant is silently ignored and the updater .sig never gets written.
# The empty password must be EXPLICIT or the bundler prompts a TTY that
# isn't there (os error 6) and skips the .sig.
export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/artifact-viewer-updater.key"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""

rustup target list --installed | grep -q x86_64-apple-darwin || rustup target add x86_64-apple-darwin

echo "== Building universal bundle (this takes a while) =="
npm run tauri build -- --target universal-apple-darwin

BUNDLE=src-tauri/target/universal-apple-darwin/release/bundle
APP=$(echo $BUNDLE/macos/*.app)
DMG=$(echo $BUNDLE/dmg/*.dmg)

echo "== Notarizing $DMG =="
xcrun notarytool submit "$DMG" --keychain-profile artifact-viewer-notary --wait

echo "== Stapling =="
xcrun stapler staple "$DMG"
xcrun stapler staple "$APP"

echo "== Gatekeeper gates =="
codesign -dv --verbose=2 "$APP" 2>&1 | grep -E 'Authority=Developer ID Application|flags=.*runtime'
spctl -a -vv -t install "$APP"
xcrun stapler validate "$DMG"

echo "== Updater artifacts =="
ls -la $BUNDLE/macos/*.app.tar.gz*

echo "== DONE =="
ls -la "$DMG"
