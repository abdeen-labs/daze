# Releasing Daze for Mac

`scripts/export-release.sh` builds the app and has Apple notarize it. `scripts/publish-release.sh` packages it and publishes it to the update host.

## How updates work

- Daze checks its feed (an appcast) once a day with [Sparkle](https://sparkle-project.org), and when the user chooses Check for updates. Only release builds check, and only when `DAZE_UPDATE_FEED` and `DAZE_UPDATE_KEY` are set.
- The update host serves the appcast and one DMG per release from the same folder. New users download the same DMGs.
- An EdDSA key signs the appcast and every DMG. Daze verifies both against its built-in public key, and the DMG before opening it.
- The app is sandboxed, so Sparkle's installer replaces it from outside the sandbox. The `-spks` and `-spki` entitlements in `Config/Daze.entitlements` let the app reach the installer.

`Info.plist` holds the Sparkle settings:

| Key | Effect |
| --- | --- |
| `SURequireSignedFeed`, `SUVerifyUpdateBeforeExtraction` | Refuse an unsigned appcast, and verify a DMG before opening it |
| `SUEnableAutomaticChecks` | Check without asking first; Settings > General has the switch |
| `SUAllowsAutomaticUpdates` = false | Never download before the user chooses to update |
| `SUEnableInstallerLauncherService` | Install from outside the sandbox |

## One-time setup

1. **Certificate.** Sign in to Xcode with the team's Apple account, and create a Developer ID Application certificate in Xcode > Settings > Accounts > Manage Certificates.
2. **Sparkle key.** Open the project in Xcode once to download Sparkle's tools, then run `generate_keys --account daze` from `~/Library/Developer/Xcode/DerivedData/Daze-*/SourcePackages/artifacts/sparkle/Sparkle/bin`. It stores the private key in the Keychain and prints the public key. Back up the private key with `generate_keys --account daze -x <file>`: keep the contents in a password manager and delete the file. **If this key is lost or replaced, installed copies can never update again.**
3. **App settings.** Add to `apple/Config/Local.xcconfig` (git-ignored):

   ```
   DAZE_UPDATE_FEED = updates.example.com/daze/appcast.xml
   DAZE_UPDATE_KEY = <public key>
   ```

4. **Update host.** The host must serve each object of an R2 bucket at the path that matches its key. Sign in with `cf auth login`, and create `scripts/release.conf` (git-ignored):

   ```
   UPDATE_BUCKET=<bucket>
   CLOUDFLARE_ACCOUNT=<account ID>
   # Optional.
   HOMEBREW_TAP=git@github.com:<owner>/homebrew-tap.git
   ```

   To add Daze to the tap with the first release, put its cask in `scripts/homebrew-cask.rb` (git-ignored). Later releases update the tap's own copy.

5. **dmgbuild.** Install it with `~/.venvs/tools/bin/python -m pip install dmgbuild`, or set `DMGBUILD` to its path.

## Cutting a release

1. In `CHANGELOG.md`, move the unreleased entries under a `## [x.y] - YYYY-MM-DD` heading. The update pill shows this section; `scripts/changelog.sh x.y` prints it.
2. Raise the version and build number in all three targets. Sparkle compares build numbers, so each release needs a higher one.

   ```sh
   for target in Daze DazeNotifications DazeTests; do
     xcrun xcodeproj setting set MARKETING_VERSION x.y --project apple/Daze.xcodeproj --target "$target"
     xcrun xcodeproj setting set CURRENT_PROJECT_VERSION n --project apple/Daze.xcodeproj --target "$target"
   done
   ```

3. Commit and push `main`.
4. Run `scripts/export-release.sh`. It builds the Rust library and the app, waits for Apple to notarize it, and exports it to `~/Developer/exports`. The archive stays in Xcode's Organizer.

   To do this in Xcode instead, run `scripts/build-ffi.sh` first, because Xcode links whatever Rust library is there, even a debug build. Then choose Product > Archive, and Distribute App > Direct Distribution.
5. Run `scripts/publish-release.sh`. For the first release, set `FIRST_RELEASE=1`. To inspect the DMG and appcast in `dist/` before publishing, run it with `UPLOAD=0` first.

The script stops before uploading if the app is not notarized, its version differs from the project's, the checkout differs from `origin/main`, the Rust library is a debug or outdated build, the Sparkle key is not the app's, the build number is not higher than the published one, the published feed is not signed with the Sparkle key, or the version has no release notes. It uploads the DMG before the appcast, reads both back, tags `v<version>`, and updates the Homebrew cask if there is one.

The DMG window comes from `scripts/dmg/`. After changing `draw-background.swift`, run `swift scripts/dmg/draw-background.swift` and commit the pictures it writes.

If it stops partway, fix the cause and run it again. It never replaces a published DMG; to ship a different build, raise the version.

## Testing updates

Launch a debug build with `-DazeSampleData YES` to go through every step with a pretend update.

To test Sparkle itself, use a debug build with its own bundle ID, because Sparkle relaunches the app without its launch arguments and the new version would open the debug database:

1. Build two versions with `DAZE_BUNDLE_ID`, `DAZE_UPDATE_KEY`, `MARKETING_VERSION`, and `CURRENT_PROJECT_VERSION` overridden on the `xcodebuild` command line, using a throwaway key.
2. Put the newer one in a DMG and sign a feed with `generate_appcast --ed-key-file <file> --embed-release-notes --download-url-prefix http://localhost:8000/ <folder>`.
3. Serve the folder on port 8000, and launch the older one with `-DazeSampleData YES -DazeLocalUpdateFeed http://localhost:8000/appcast.xml`.

`-DazeLocalUpdateFeed` accepts only localhost addresses and exists only in debug builds.
