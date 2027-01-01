# Releasing Daze for Mac

`scripts/export-release.sh` builds, notarizes, and exports the macOS app. `scripts/publish-release.sh` packages the DMG, signs the appcast, and uploads both to the update host.

## How updates work

- Daze checks its [Sparkle](https://sparkle-project.org) appcast feed daily and whenever the user selects Check for updates. Only Release builds check, and only when `DAZE_UPDATE_FEED` and `DAZE_UPDATE_KEY` are configured.
- The update host serves `appcast.xml` and one DMG per release from the same directory. Direct downloads use the same DMGs.
- An EdDSA key signs both the appcast and each DMG. Daze verifies both signatures against its embedded public key, verifying the DMG before extraction.
- Because the app is sandboxed, Sparkle's installer service replaces the bundle from outside the sandbox. The `-spks` and `-spki` entitlements in `Config/Daze.entitlements` permit communication with that service.

`Info.plist` configures Sparkle:

| Key | Effect |
| --- | --- |
| `SURequireSignedFeed`, `SUVerifyUpdateBeforeExtraction` | Reject unsigned appcasts and verify the DMG signature before extraction |
| `SUEnableAutomaticChecks` | Enable scheduled update checks by default; controlled in Settings > General |
| `SUAllowsAutomaticUpdates` = false | Never download updates automatically before user confirmation |
| `SUEnableInstallerLauncherService` | Run the Sparkle installer outside the app sandbox |

## One-time setup

1. **Certificate.** Sign in to Xcode with the team Apple account and create a Developer ID Application certificate in Xcode > Settings > Accounts > Manage Certificates.
2. **Sparkle key.** Open the project in Xcode once to resolve Sparkle's tools, then run `generate_keys --account daze` from `~/Library/Developer/Xcode/DerivedData/Daze-*/SourcePackages/artifacts/sparkle/Sparkle/bin`. This stores the private key in the Keychain and prints the public key. Export a backup with `generate_keys --account daze -x <file>`, store its contents in a password manager, and delete the exported file. **If this key is lost or replaced, existing installations cannot verify future updates.**
3. **App settings.** Add to `apple/Config/Local.xcconfig` (git-ignored):

   ```
   DAZE_UPDATE_FEED = updates.example.com/daze/appcast.xml
   DAZE_UPDATE_KEY = <public key>
   ```

4. **Update host.** Configure the host to serve each R2 bucket object at a path matching its key. Sign in with `cf auth login` and create `scripts/release.conf` (git-ignored):

   ```
   UPDATE_BUCKET=<bucket>
   CLOUDFLARE_ACCOUNT=<account ID>
   # Optional.
   HOMEBREW_TAP=git@github.com:<owner>/homebrew-tap.git
   ```

   To add Daze to the tap on the first release, place its cask file at `scripts/homebrew-cask.rb` (git-ignored). Subsequent releases update the tap's copy directly.

5. **dmgbuild.** Install with `~/.venvs/tools/bin/python -m pip install dmgbuild`, or set `DMGBUILD` to its path.

## Cutting a release

1. In `CHANGELOG.md`, move unreleased entries under a `## [x.y] - YYYY-MM-DD` heading. The in-app update preview renders this section; verify it with `scripts/changelog.sh x.y`.
2. Increment the marketing version and build number across all three targets. Sparkle compares build numbers (`CURRENT_PROJECT_VERSION`), so each release requires a strictly higher value.

   ```sh
   for target in Daze DazeNotifications DazeTests; do
     xcrun xcodeproj setting set MARKETING_VERSION x.y --project apple/Daze.xcodeproj --target "$target"
     xcrun xcodeproj setting set CURRENT_PROJECT_VERSION n --project apple/Daze.xcodeproj --target "$target"
   done
   ```

3. Commit and push `main`.
4. Run `scripts/export-release.sh`. It builds the Rust library and Release app, waits for Apple notarization, and exports `Daze.app` to `~/Developer/exports`, retaining the archive in Xcode Organizer.

   To export manually in Xcode, run `scripts/build-ffi.sh` first (Xcode links whichever static library is present, including debug builds), then run Product > Archive followed by Distribute App > Direct Distribution.
5. Run `scripts/publish-release.sh`. Pass `FIRST_RELEASE=1` for the initial release. To inspect `dist/` before uploading, run with `UPLOAD=0` first.

`publish-release.sh` aborts before uploading if the app is not notarized, its version differs from the project, the working tree differs from `origin/main`, the Rust library is a debug or stale build, the Keychain Sparkle key does not match `SUPublicEDKey`, the build number is not higher than the published build, the published appcast fails signature verification, or `CHANGELOG.md` has no entry for the version. On publish, it uploads the DMG before `appcast.xml`, verifies both by readback, pushes tag `v<version>`, and updates the Homebrew cask if configured.

DMG layout assets live in `scripts/dmg/`. After editing `draw-background.swift`, run `swift scripts/dmg/draw-background.swift` and commit the generated PNGs.

If the script fails partway, fix the issue and re-run it. It never overwrites a published DMG; to ship a replacement build, increment the version.

## Testing updates

Launch a Debug build with `-DazeSampleData YES` to step through the update UI using a simulated update.

To test Sparkle end-to-end, use a Debug build with a distinct bundle ID so the relaunched build (which drops launch arguments) does not open the regular debug database:

1. Build two versions overriding `DAZE_BUNDLE_ID`, `DAZE_UPDATE_KEY`, `MARKETING_VERSION`, and `CURRENT_PROJECT_VERSION` on the `xcodebuild` command line, using a throwaway EdDSA key.
2. Package the newer build in a DMG and generate a signed feed with `generate_appcast --ed-key-file <file> --embed-release-notes --download-url-prefix http://localhost:8000/ <folder>`.
3. Serve the directory on port 8000 and launch the older build with `-DazeSampleData YES -DazeLocalUpdateFeed http://localhost:8000/appcast.xml`.

`-DazeLocalUpdateFeed` accepts only `localhost` URLs and is available only in Debug builds.
