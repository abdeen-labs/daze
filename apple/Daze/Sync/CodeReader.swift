import Foundation

#if os(iOS)
    import AVFoundation
    import VisionKit
#endif

/// Whether the camera can read a code here.
enum CameraPermission {
    /// There's no camera that can, as in the simulator, or it is restricted.
    case unsupported
    case notAsked, denied, allowed
}

/// Access to the camera, which tests replace.
struct CameraAccess {
    let permission: () -> CameraPermission
    /// Shows the system's request and returns whether it was granted.
    let request: () async -> Bool

    #if os(iOS)
        static let system = CameraAccess(
            permission: {
                guard DataScannerViewController.isSupported else { return .unsupported }
                return switch AVCaptureDevice.authorizationStatus(for: .video) {
                case .notDetermined: .notAsked
                case .authorized: .allowed
                case .denied: .denied
                default: .unsupported
                }
            },
            request: { await AVCaptureDevice.requestAccess(for: .video) })
    #endif
}

/// Gets a code from the other device: scanned, or typed where that isn't possible.
@Observable
final class CodeReader {
    enum Mode: Equatable {
        /// Nothing is asked for yet.
        case ready
        case scanning
        case typing
    }

    private(set) var mode = Mode.ready
    /// Why the last code wasn't accepted. The next one can still be right.
    private(set) var failure: String?
    private(set) var isReading = false
    private(set) var permission: CameraPermission
    var typed = ""

    @ObservationIgnored private let camera: CameraAccess
    @ObservationIgnored private let activity: EngineActivity

    init(_ activity: EngineActivity, camera: CameraAccess) {
        self.activity = activity
        self.camera = camera
        permission = camera.permission()
    }

    var canScan: Bool { permission == .notAsked || permission == .allowed }

    /// Only from a tap, because it may ask for the camera.
    func scan() async {
        permission = camera.permission()
        if permission == .notAsked {
            permission = await camera.request() ? .allowed : .denied
        }
        failure = nil
        mode = permission == .allowed ? .scanning : .typing
    }

    func type() {
        failure = nil
        mode = .typing
    }

    /// The camera stopped working.
    func cameraFailed() {
        permission = .unsupported
        if mode == .scanning { mode = .typing }
    }

    /// Hands a code on. If it is refused, reading goes on. The camera sees the same code many
    /// times, so what comes while one is being looked at is left out.
    func read(_ code: String, _ accept: (String) async throws -> Void) async {
        guard !isReading else { return }
        isReading = true
        defer { isReading = false }
        failure = nil
        do {
            try await accept(code)
            typed = ""
            mode = .ready
        } catch {
            failure = UserNotice(error, during: activity).message
        }
    }
}
