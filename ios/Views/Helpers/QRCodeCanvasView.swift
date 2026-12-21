import SwiftUI

/// Renderizza un QR code direttamente in SwiftUI Canvas a partire dalla
/// bit-matrix calcolata da `QRCode.encode`. Nessun CoreImage, niente async:
/// il primo frame è già il QR finale.
struct QRCodeCanvasView: View {
    let link: String

    var body: some View {
        let matrix = Self.buildMatrix(link)
        Canvas { ctx, size in
            guard !matrix.isEmpty else { return }
            let n = matrix.count
            let cell = min(size.width, size.height) / CGFloat(n)
            ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .color(.white))
            for y in 0..<n {
                for x in 0..<n where matrix[y][x] {
                    ctx.fill(
                        Path(CGRect(x: CGFloat(x) * cell, y: CGFloat(y) * cell, width: cell, height: cell)),
                        with: .color(.black)
                    )
                }
            }
        }
        .drawingGroup()
        .accessibilityLabel("QR code")
    }

    private static func buildMatrix(_ text: String) -> [[Bool]] {
        guard let qr = try? QRCode.encode(text: text, ecl: .low) else { return [] }
        let n = qr.size
        var rows: [[Bool]] = Array(repeating: Array(repeating: false, count: n), count: n)
        for y in 0..<n {
            for x in 0..<n {
                rows[y][x] = qr.getModule(x: x, y: y)
            }
        }
        return rows
    }
}
