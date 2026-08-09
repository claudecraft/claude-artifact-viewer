# Releasing the macOS build

## One-time setup (done 2026-08-09)

- **Signing**: "Developer ID Application: NAME (TEAMID)" in the
  login keychain. (Ignore the "Apple Development (TEAMID)" identity — that
  is Xcode's free personal team and cannot notarize.)
- **Notarization**: keychain profile `artifact-viewer-notary`
  (`xcrun notarytool store-credentials … --team-id TEAMID`).
- **Updater key**: `~/.tauri/artifact-viewer-updater.key`.
  ⚠️ **Back this file up to the password manager.** If it is lost, shipped
  apps can never verify another update — every user reinstalls by hand.
  The matching public key is baked into `tauri.conf.json`.

## Cutting a release

1. Bump `version` in `mac/src-tauri/tauri.conf.json` (and keep the tag equal:
   the CI guard fails the build on mismatch, same rule as the Windows csproj).
2. Local build + notarize + verify: `mac/tests/release-build.sh`.
3. Tag `v2.x.y[-beta.N]` and push. CI (`release.yml`, `mac` job) builds,
   notarizes and creates the GitHub release; anything with a `-` in the tag is
   marked **prerelease**, which keeps it invisible to the Windows v1.x update
   checker and to `releases/latest`.
4. Beta updates flow through the rolling `beta-latest` release: upload the new
   `latest.json` (from `mac/tests/make-latest-json.py`) to that release so
   beta installs see it at the first updater endpoint. Retire `beta-latest`
   when v2 goes stable.

## CI secrets (set on the GitHub repo before the first v2 tag)

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | base64 of the Developer ID Application `.p12` export |
| `APPLE_CERTIFICATE_PASSWORD` | the `.p12` export password |
| `APPLE_ID` | APPLE_ID |
| `APPLE_PASSWORD` | an app-specific password |
| `APPLE_TEAM_ID` | TEAMID |
| `TAURI_SIGNING_PRIVATE_KEY` | contents of `~/.tauri/artifact-viewer-updater.key` |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | empty (key generated with --ci) |
