# Daze

A native calendar for macOS and iPhone, with a Rust core and an end-to-end encrypted alert
server. It reads and edits Google and iCloud calendars, keeps its own local calendars, and
subscribes to calendar links.

`docs/spec.md` is the build spec. To build, run `scripts/build-ffi.sh` and then build the `Daze`
scheme in `apple/Daze.xcodeproj`. `docs/google.md` covers Google sign-in and `docs/server.md` the
alert server.

## License

Copyright Abdeen Industries. Daze is free software under the GNU General Public License,
version 3 or later. See `LICENSE`.

## Contributing

Abdeen Industries holds the copyright in Daze and also distributes it on terms other than the
GPL's, including through Apple's App Store. By submitting a contribution you keep your copyright
in it, and you grant Abdeen Industries a perpetual, worldwide, royalty-free, irrevocable license
to use, change, sublicense and distribute it on any terms. Don't submit anything you can't grant
that for.
