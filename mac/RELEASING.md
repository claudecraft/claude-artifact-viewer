# Releasing the macOS build

## One-time setup (done 2026-08-09)

- **Signing**: the **Developer ID Application** identity in the login keychain.
  `security find-identity -v -p codesigning` prints it. (Ignore any plain
  "Apple Development" identity — that is Xcode's free personal team and cannot
  notarize.) The identity string is deliberately not written down here: it
  embeds the maintainer's legal name and this file is public. See
  *Values kept out of this file* below.
- **Notarization**: keychain profile `artifact-viewer-notary`
  (`xcrun notarytool store-credentials … --team-id <TEAM_ID>`).
- **Updater key**: `~/.tauri/artifact-viewer-updater.key`.
  ⚠️ **Back this file up to the password manager.** If it is lost, shipped
  apps can never verify another update — every user reinstalls by hand.
  The matching public key is baked into `tauri.conf.json`.

## Cutting a release

1. Bump `version` in `mac/src-tauri/tauri.conf.json` and keep the tag equal to it.
2. Build, notarize and verify on a Mac: `mac/tests/release-build.sh`.
3. Tag `v2.x.y[-beta.N]`, push the tag, and create the GitHub release by hand
   from that tag, uploading the `.dmg` and updater bundle the script produced.
   Mark anything with a `-` in the tag as **prerelease**: that keeps it
   invisible to the Windows v1.x update checker and to `releases/latest`.

   There is no macOS job in CI yet. `release.yml` builds only the Windows exe,
   so pushing a `v2` tag does not build or publish anything for the Mac. The tag
   still matches `v*` and starts that Windows job, which then fails its
   tag-matches-csproj check: expect a red run, and nothing gets published. The
   secrets below are already set and ready for when a macOS job is added.
4. Beta updates flow through the rolling `beta-latest` release: upload the new
   `latest.json` (from `mac/tests/make-latest-json.py`) to that release so
   beta installs see it at the first updater endpoint. Retire `beta-latest`
   when v2 goes stable.

## CI secrets (set on the GitHub repo before the first v2 tag)

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | base64 of the Developer ID Application `.p12` export |
| `APPLE_CERTIFICATE_PASSWORD` | the `.p12` export password |
| `APPLE_ID` | the Apple ID used for notarization |
| `APPLE_PASSWORD` | an app-specific password |
| `APPLE_TEAM_ID` | the 10-character Apple Developer Team ID |
| `TAURI_SIGNING_PRIVATE_KEY` | contents of `~/.tauri/artifact-viewer-updater.key` |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | empty (key generated with --ci) |

## Values kept out of this file

This repository is public and the project is published under a standalone
identity, so the concrete signing values live in the password manager, not here:
the Developer ID identity string (which contains a legal name), the Apple Team
ID, and the notarization Apple ID. They are already set as GitHub Actions
secrets; the table above names them so a rotation knows what to replace.

`mac/tests/release-build.sh` reads `APPLE_SIGNING_IDENTITY` from the
environment for the same reason, and fails with instructions if it is unset
rather than quietly producing an unsigned build.
