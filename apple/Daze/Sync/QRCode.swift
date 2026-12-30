import CoreImage.CIFilterBuiltins
import SwiftUI

/// A text as a QR code, always black on white, with the empty margin that scanners need.
struct QRCode: View {
    let text: String
    var side: CGFloat = 248

    var body: some View {
        if let image = Self.image(of: text) {
            Image(decorative: image, scale: 1)
                .resizable()
                .interpolation(.none)
                .scaledToFit()
                .padding(Theme.Space.xl)
                .frame(width: side, height: side)
                .background(.white, in: .rect(cornerRadius: Theme.Radius.control))
                .accessibilityElement()
                .accessibilityLabel("QR code")
                .accessibilityAddTraits(.isImage)
        }
    }

    /// One pixel for each square.
    static func image(of text: String) -> CGImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        return CIContext().createCGImage(output, from: output.extent)
    }
}
