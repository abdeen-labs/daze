// swift-tools-version: 6.2
import PackageDescription

// Wraps the Rust engine. `scripts/build-ffi.sh` writes both the XCFramework and
// `Sources/DazeFFI/Generated`; neither is in git, so run it before the first build.
//
// Don't set `defaultIsolation` here: the generated code must stay nonisolated.
let package = Package(
    name: "DazeFFI",
    platforms: [.macOS("27.0"), .iOS("27.0")],
    products: [
        .library(name: "DazeFFI", targets: ["DazeFFI"])
    ],
    targets: [
        .binaryTarget(name: "daze_ffiFFI", path: "daze_ffiFFI.xcframework"),
        .target(name: "DazeFFI", dependencies: ["daze_ffiFFI"]),
    ],
    swiftLanguageModes: [.v6]
)
