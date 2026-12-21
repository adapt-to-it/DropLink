import SwiftUI

// MARK: - Format Helpers

enum FormatHelpers {
    static func fileSize(_ bytes: UInt64) -> String {
        formatBytes(bytes)
    }

    static func elapsed(_ secs: UInt64) -> String {
        if secs < 60 {
            return "\(secs)s fa"
        } else if secs < 3600 {
            return "\(secs / 60)m fa"
        } else {
            return "\(secs / 3600)h fa"
        }
    }

    /// Formatta velocità in bytes/sec → "1.2 MB/s"
    static func speed(_ bytesPerSec: UInt64) -> String {
        formatBytes(bytesPerSec, suffix: "/s", kbFormat: "%.0f")
    }

    /// Formatta ETA in secondi → "2m 15s", "< 1s", "45s"
    static func eta(_ secs: UInt64) -> String {
        if secs == 0 { return "< 1s" }
        if secs < 60 { return "\(secs)s" }
        if secs < 3600 {
            let m = secs / 60
            let s = secs % 60
            return s > 0 ? "\(m)m \(s)s" : "\(m)m"
        }
        let h = secs / 3600
        let m = (secs % 3600) / 60
        return m > 0 ? "\(h)h \(m)m" : "\(h)h"
    }

    // MARK: - Private

    private static func formatBytes(_ bytes: UInt64, suffix: String = "", kbFormat: String = "%.1f") -> String {
        let kb: UInt64 = 1024
        let mb = kb * 1024
        let gb = mb * 1024
        if bytes >= gb {
            return String(format: "%.1f GB\(suffix)", Double(bytes) / Double(gb))
        } else if bytes >= mb {
            return String(format: "%.1f MB\(suffix)", Double(bytes) / Double(mb))
        } else if bytes >= kb {
            return String(format: "\(kbFormat) KB\(suffix)", Double(bytes) / Double(kb))
        } else {
            return "\(bytes) B\(suffix)"
        }
    }
}

#Preview("FormatHelpers") {
    ZStack {
        Theme.backgroundGradientStart.ignoresSafeArea()
        VStack(spacing: 12) {
            Text("512 B = \(FormatHelpers.fileSize(512))")
            Text("1.5 KB = \(FormatHelpers.fileSize(1536))")
            Text("2.3 MB = \(FormatHelpers.fileSize(2411724))")
            Text("1.0 GB = \(FormatHelpers.fileSize(1073741824))")
            Divider()
            Text("30s = \(FormatHelpers.elapsed(30))")
            Text("120s = \(FormatHelpers.elapsed(120))")
            Text("7200s = \(FormatHelpers.elapsed(7200))")
        }
        .foregroundColor(.white)
        .font(.system(size: 14, design: .monospaced))
    }
}
