import Foundation

#if os(iOS)
    import AVFoundation
    import VisionKit
#endif

/// Camera availability for scanning a pairing code.
enum CameraPermission {
    /// Camera scanning is unavailable (for example, in the simulator or when restricted).
    case unsupported
    case notAsked, denied, allowed
}

/// Camera permission and request hooks, replaceable in tests.
struct CameraAccess {
    let permission: () -> CameraPermission
    /// Prompts for camera access and returns whether it was granted.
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

/// Reads a pairing code from another device via the camera or manual entry.
@Observable
final class CodeReader {
    enum Mode: Equatable {
        /// Waiting for the user to choose scanning or manual entry.
        case ready
        case scanning
        case typing
    }

    private(set) var mode = Mode.ready
    /// Error from the last submitted code; subsequent attempts can still succeed.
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

    /// Starts scanning; call only from a user action since it may request camera permission.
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

    /// Falls back to manual entry if the camera becomes unavailable.
    func cameraFailed() {
        permission = .unsupported
        if mode == .scanning { mode = .typing }
    }

    /// Submits a code. Ignores duplicate camera reads while a submission is in progress.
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
