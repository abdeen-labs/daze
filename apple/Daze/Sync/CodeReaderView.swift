#if os(iOS)
    import SwiftUI
    import Vision
    import VisionKit

    /// Scans the other device's code, or takes it typed. The surrounding sheet has the
    /// instructions and Cancel.
    struct CodeReaderView: View {
        @Environment(\.openURL) private var openURL
        @Environment(\.scenePhase) private var scenePhase

        @Bindable var reader: CodeReader
        /// What has to be filled in first.
        var canRead = true
        let accept: (String) async throws -> Void

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                switch reader.mode {
                case .ready:
                    if reader.canScan { scanButton.mainButtonStyle() }
                    typeButton
                case .scanning:
                    QRScanner(isActive: scenePhase == .active) { code in
                        Task { await reader.read(code, accept) }
                    } onFailure: {
                        reader.cameraFailed()
                    }
                    .frame(maxWidth: .infinity)
                    .aspectRatio(1, contentMode: .fit)
                    .clipShape(.rect(cornerRadius: Theme.Radius.control))
                    .accessibilityLabel("Camera, looking for a code")
                    failure
                    typeButton
                case .typing:
                    typing
                    failure
                    Button {
                        Task { await reader.read(reader.typed, accept) }
                    } label: {
                        Text("Use This Code").frame(maxWidth: .infinity)
                    }
                    .mainButtonStyle()
                    .disabled(reader.isReading || reader.typed.allSatisfy(\.isWhitespace))
                    if reader.canScan { scanButton }
                }
            }
            .controlSize(.large)
            .disabled(!canRead)
        }

        @ViewBuilder private var failure: some View {
            if let failure = reader.failure { SettingsWarning(message: Text(failure)) }
        }

        private var scanButton: some View {
            Button {
                Task { await reader.scan() }
            } label: {
                Label("Scan Code", systemImage: "qrcode.viewfinder").frame(maxWidth: .infinity)
            }
        }

        private var typeButton: some View {
            Button { reader.type() } label: {
                Text("Enter the Code Instead").frame(maxWidth: .infinity)
            }
        }

        @ViewBuilder private var typing: some View {
            switch reader.permission {
            case .denied:
                VStack(alignment: .leading, spacing: Theme.Space.s) {
                    Text("Daze may not use the camera. Allow it in Settings, or enter the code here.")
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Open Settings") {
                        if let url = URL(string: UIApplication.openSettingsURLString) {
                            openURL(url)
                        }
                    }
                }
            case .unsupported:
                Text("The camera can’t be used here. Enter the code that’s shown next to the picture.")
                    .fixedSize(horizontal: false, vertical: true)
            case .notAsked, .allowed:
                EmptyView()
            }
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text("Code")
                TextField("", text: $reader.typed, axis: .vertical)
                    .font(.body.monospaced())
                    .codeEntry()
                    .sheetField("Code")
                    .privacySensitive()
                Text("It begins with DAZE. Spaces and line breaks don’t matter.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    /// The system's scanner, for QR codes only.
    private struct QRScanner: UIViewControllerRepresentable {
        let isActive: Bool
        let onCode: (String) -> Void
        let onFailure: () -> Void

        func makeCoordinator() -> Coordinator { Coordinator() }

        func makeUIViewController(context: Context) -> DataScannerViewController {
            let scanner = DataScannerViewController(
                recognizedDataTypes: [.barcode(symbologies: [.qr])], isGuidanceEnabled: true,
                isHighlightingEnabled: true)
            scanner.delegate = context.coordinator
            return scanner
        }

        func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
            context.coordinator.onCode = onCode
            context.coordinator.onFailure = onFailure
            guard isActive else {
                scanner.stopScanning()
                return
            }
            guard !scanner.isScanning else { return }
            do {
                try scanner.startScanning()
            } catch {
                // Not while the view is being updated.
                Task { context.coordinator.onFailure() }
            }
        }

        static func dismantleUIViewController(
            _ scanner: DataScannerViewController, coordinator: Coordinator
        ) {
            scanner.stopScanning()
        }

        final class Coordinator: DataScannerViewControllerDelegate {
            var onCode: (String) -> Void = { _ in }
            var onFailure: () -> Void = {}

            func dataScanner(
                _ scanner: DataScannerViewController, didAdd items: [RecognizedItem],
                allItems: [RecognizedItem]
            ) {
                for case .barcode(let barcode) in items {
                    if let code = barcode.payloadStringValue { onCode(code) }
                }
            }

            func dataScanner(
                _ scanner: DataScannerViewController,
                becameUnavailableWithError error: DataScannerViewController.ScanningUnavailable
            ) {
                onFailure()
            }
        }
    }
#endif
