# UniFFI and the Swift build (researched 2026-12-29)

See "Verified on Xcode 27.3" for what was tested here and what was not.

## Version
- `uniffi` 0.33 (0.33.0 released 2026-11-25). Proc-macros only (`uniffi::setup_scaffolding!()`),
  no UDL. `uniffi-bindgen-swift` always runs in library mode.
- 0.33: when package and library names differ, the module name defaults to the library name
  (`daze_ffi`). `&mut [u8]` becomes `inout Data` (sync only).
- Risk: the generated `RustBuffer(bytes:)` initializer can collide with `Data.bytes` from
  Swift 6.2 (issue #2803, "Ambiguous use of 'bytes'"). The fix (PR #3131) is unreleased. It
  reportedly does not reproduce on Swift 6.4.4.
- Swift 6 support is still called partial upstream (tracking issue #2448).

## Build: static library to XCFramework
- `crate-type = ["lib", "staticlib"]` on `daze-ffi`; a `uniffi-bindgen-swift` bin in the
  workspace (`uniffi::uniffi_bindgen_swift()`), both already set up.
- Targets: `aarch64-apple-darwin`, `aarch64-apple-ios`, `aarch64-apple-ios-sim`. Skip x86_64.
  If a generic simulator build asks for it, set `EXCLUDED_ARCHS[sdk=iphonesimulator*] = x86_64`.
- Bindgen flags (from `uniffi/src/cli/swift.rs`): `<lib> <out> --swift-sources`,
  `<lib> <hdr> --headers`, `<lib> <hdr> --modulemap --module-name daze_ffiFFI
  --modulemap-filename module.modulemap`.
- Do **not** pass `--xcframework`. It emits `framework module`, which fails with
  static-library XCFrameworks (#2646).
- Put the header and module map in a subdirectory named exactly like the C module
  (`include/daze_ffiFFI/`). Issue #2917 (open) reports `cannot find type 'RustBuffer'` on
  Xcode 26 and 27 otherwise, and the subdirectory avoids `module.modulemap` collisions.
- Bindgen reads metadata from the library. `strip` (`"symbols"`, `"debuginfo"`) and `lto`
  (`"thin"`, `"fat"`) in the release profile do not break that for the Mac static library.

```sh
bindgen() { cargo run -q -p uniffi-bindgen --bin uniffi-bindgen-swift -- "$@"; }
bindgen "$LIB" "$OUT/swift" --swift-sources
bindgen "$LIB" "$HDR" --headers
bindgen "$LIB" "$HDR" --modulemap --module-name daze_ffiFFI --modulemap-filename module.modulemap
xcodebuild -create-xcframework \
  -library target/aarch64-apple-darwin/release/libdaze_ffi.a  -headers "$OUT/include" \
  -library target/aarch64-apple-ios/release/libdaze_ffi.a     -headers "$OUT/include" \
  -library target/aarch64-apple-ios-sim/release/libdaze_ffi.a -headers "$OUT/include" \
  -output <package>/daze_ffiFFI.xcframework
```

## Xcode packaging
- Use a local Swift package: a `binaryTarget` for the XCFramework plus a source target that
  holds the generated `.swift` file. This gives the generated code its own module.
- The generated file wraps `import daze_ffiFFI` in `#if canImport(daze_ffiFFI)`, so a broken
  module map shows up as `cannot find type 'RustBuffer'`, not as a missing module.
- Generated code fails to compile in a module with default MainActor isolation (#2818). Do
  not set `.defaultIsolation` on the package; SwiftPM's default is nonisolated.
- If Swift 6 mode errors in generated code, set `.swiftLanguageMode(.v5)` on that target only.
- In the app, write foreign-trait implementations as `nonisolated final class`, `actor`, or
  `@MainActor final class`; synchronous methods must be `nonisolated` in the last two.
- Generated shapes: protocols are `AnyObject, Sendable`; objects are
  `open class ... @unchecked Sendable`; records and enums are `Sendable`.

## Async
- `#[uniffi::export] async fn` becomes Swift `async` (`async throws` for `Result`). Swift's
  executor polls the future, so no Rust runtime is needed unless the code uses tokio APIs.
- `#[uniffi::export(async_runtime = "tokio")]` needs the `tokio` feature. Without a
  runtime of our own it uses one current-thread runtime with a single worker; for real background work own a multi-thread
  `Runtime` in Rust and spawn onto it.
- Swift `Task.cancel()` does not reach Rust. Export a cancel handle if cancellation matters.

## Foreign-implemented traits
```rust
#[uniffi::export(foreign)]          // (rust, foreign) if Rust also implements it
pub trait Keychain: Send + Sync {
    fn get(&self, key: String) -> Result<Option<Vec<u8>>, PlatformError>;
}

#[uniffi::export(foreign)]          // uniffi attribute outside async_trait
#[async_trait::async_trait]
pub trait CalendarSource: Send + Sync { async fn events(&self, start: i64, end: i64) -> Result<Vec<Event>, PlatformError>; }

impl From<uniffi::UnexpectedUniFFICallbackError> for PlatformError { /* map e.reason */ }
```
- Rust holds these as `Arc<dyn Trait>`. Calls can arrive on any thread.
- Return `Result` from every method that can fail. A foreign error without a `Result` panics;
  so does an unexpected error without the `From` impl.
- Parameters are passed by value. Cycles between Rust and Swift objects leak; use `[weak self]`.

## Types and limits
| Rust | Swift |
|---|---|
| `#[derive(uniffi::Record)]` | struct with `var` fields |
| `#[derive(uniffi::Enum)]` | enum with associated values |
| `#[derive(uniffi::Object)]` | class plus protocol; `Send + Sync`, no `&mut self` |
| `#[derive(uniffi::Error)]` | `enum: Swift.Error, LocalizedError` |
| `Option`, `Vec`, `HashMap` | `T?`, array, dictionary |
| `Vec<u8>` | `Data` |
| `SystemTime`, `Duration` | `Date`, `TimeInterval` |

- `errorDescription` is `String(reflecting: self)`, so map errors to UI text yourself.
- Custom types: `uniffi::custom_type!(Timestamp, i64, { lower: |t| t.0, try_lift: |v| Ok(Timestamp(v)) });`
  Prefer integer milliseconds for instants, because `Date` is a `Double`.
- Avoid `HashSet`, exported generics, tuples and 128-bit integers. Everything is copied and
  serialized, so page large queries. Keep `#[cfg]` outside `#[uniffi::export]` blocks.

## Deployment targets and C dependencies
- `MACOSX_DEPLOYMENT_TARGET` and `IPHONEOS_DEPLOYMENT_TARGET` must be set for every cargo
  invocation (done in `.cargo/config.toml`). Unset, rustc targets a far older OS than `cc`
  does, which reportedly causes `___chkstk_darwin` link errors with `aws-lc-sys` and `ring`. That did
  not reproduce for a Mac debug build (see below).
- `rusqlite` with `bundled` has no known iOS simulator problem.
- `aws-lc-rs` lists both iOS targets as passing. `rustls` 0.23 defaults to `aws-lc-rs`; from
  0.24 the provider must be chosen explicitly, so choose one explicitly now.

## Verified on Xcode 27.3
Tested with uniffi 0.33.0, Swift 6 language mode, and throwaway exports called from Swift
Testing on macOS and the iPhone 18 Pro simulator, using a SwiftPM test target.

**Binding shapes.** All of these round-trip: a record with nested `Option`, `Vec`, bytes and
enum fields; an enum with associated values; a thrown error; an object with methods; plain and
tokio `async fn`; an `i64` timestamp newtype; and a foreign trait with one sync and one async
method, called from a `std::thread` and from the workers of a multi-thread runtime.
- The generated package code compiles in Swift 6 mode without warnings. The `Data.bytes`
  ambiguity (#2803) does not occur, so `.swiftLanguageMode(.v5)` is not needed.
- `custom_type!` over `i64` generates `public typealias Timestamp = Int64`, so Swift gets no
  type safety from the newtype.
- Enum cases are lower camel case (`.timed`), but error cases keep Rust's spelling
  (`ProofError.NotFound(id:)`).
- An error of any other type thrown by Swift reaches Rust through
  `From<UnexpectedUniFFICallbackError>`, with the Swift error's description as `reason`.
- To run on our own runtime, `spawn` onto it and await the handle inside the exported
  `async fn`. The spawned work then calls Swift from that runtime's worker threads.

**Isolation.** The app side was tested with default MainActor isolation plus the
`NonisolatedNonsendingByDefault` and `InferIsolatedConformances` upcoming features, and also
with no isolation settings. Both work. With default MainActor isolation:

| Implementation of a foreign trait | Result |
|---|---|
| `nonisolated final class` with immutable or `Mutex` state | compiles |
| `final class` with no annotation | compiles; the `Sendable` protocol makes it nonisolated |
| either of the above with a `var` | error: mutable stored property in a `Sendable` class |
| `actor` or `@MainActor final class`, sync methods `nonisolated` | compiles; may hold `var` state |
| `actor` or `@MainActor final class`, isolated sync method | error: conformance crosses into isolated code |

The app target keeps the template's settings: `SWIFT_DEFAULT_ACTOR_ISOLATION = MainActor` and
`SWIFT_APPROACHABLE_CONCURRENCY = YES`. Setting `.defaultIsolation(MainActor.self)` on the package itself does fail to compile (#2818).

**Build.**
- Header folders without the `daze_ffiFFI/` subdirectory also built with both `swift build`
  and `xcodebuild` for macOS, so #2917 did not reproduce. Keep the subdirectory anyway: it
  avoids `module.modulemap` collisions with other static libraries.
- A `generic/platform=iOS Simulator` build succeeds without excluding x86_64.
- An XCFramework that lacks a slice fails clearly: "no library for this platform was found".
- Link `DazeFFI` into the app target only. Hosted tests can `import DazeFFI` and resolve it from
  the app; linking it into the test bundle too could load a second copy of the Rust state.
- Xcode drops the hardened runtime from ad hoc Debug builds ("Disabling hardened runtime with
  ad-hoc codesigning"). The ad hoc Release build has it.
- With `MACOSX_DEPLOYMENT_TARGET` unset, a debug Mac binary that links `aws-lc-sys` through
  `reqwest` linked and ran, but targeted macOS 11.0 instead of 27.0. `ring` is not in the
  dependency graph on Apple targets. The iOS targets were not tested without the variable.

Sources: mozilla.github.io/uniffi-rs (Swift, futures, foreign traits, types pages), the
uniffi-rs changelog and issues #2448 #2646 #2803 #2818 #2917, Xcode 27 release notes,
aws.github.io/aws-lc-rs/platform_support.html.
