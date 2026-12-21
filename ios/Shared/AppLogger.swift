//
//  AppLogger.swift
//  DropLink — Shared
//
//  Centralised logger usato da tutti i target Swift (macOS app, macOS XPC,
//  macOS Extension, iOS app, iOS ShareExtension).
//  Formato output: [HH:mm:ss.SSS] [LEVEL] [Domain] [File.swift:line] message
//

import Foundation

final class AppLogger {

    static let shared = AppLogger()

    // MARK: - Level

    enum Level: String {
        case debug   = "DEBUG"
        case info    = "INFO"
        case warning = "WARNING"
        case error   = "ERROR"

        var ordinal: Int {
            switch self {
            case .debug:   return 0
            case .info:    return 1
            case .warning: return 2
            case .error:   return 3
            }
        }
    }

    // MARK: - Domain

    enum Domain: String {
        case app          = "App"
        case discovery    = "Discovery"
        case transfer     = "Transfer"
        case xpc          = "XPC"
        case shareExt     = "ShareExt"
        case filePicker   = "FilePicker"
        case receive      = "Receive"
        case remote       = "Remote"
        case perfDiag     = "PerfDiag"
        case network      = "Network"
        case permissions  = "Permissions"
        case liveActivity = "LiveActivity"
        case bgTask       = "BGTask"
        case general      = "General"
    }

    // MARK: - Configuration

    #if DEBUG
    var minimumLevel: Level = .debug
    #else
    var minimumLevel: Level = .info
    #endif

    /// Serial queue dedicata per I/O di log. `print()` è sincrono su stdout
    /// e può bloccare il main thread se il consumer dello stdout rallenta
    /// (osservato durante remote transfer: eventi progress frequenti →
    /// saturazione pipe → main thread bloccato in fwrite → UI freeze).
    /// Spostandolo fuori dal main thread, il logging non blocca più la UI.
    private static let ioQueue = DispatchQueue(
        label: "it.mabba.DropLink.AppLogger",
        qos: .utility
    )

    private init() {}

    // MARK: - Core log method

    func log(
        _ level: Level,
        _ domain: Domain,
        _ message: @autoclosure () -> String,
        file: String = #file,
        line: Int = #line
    ) {
        guard level.ordinal >= minimumLevel.ordinal else { return }
        let message = message()
        let fileName  = (file as NSString).lastPathComponent
        let timestamp = Self.dateFormatter.string(from: Date())
        let line = "[\(timestamp)] [\(level.rawValue)] [\(domain.rawValue)] [\(fileName):\(line)] \(message)"
        Self.ioQueue.async {
            print(line)
        }
    }

    // MARK: - Convenience static methods

    static func debug(
        _ domain: Domain,
        _ message: @autoclosure () -> String,
        file: String = #file,
        line: Int = #line
    ) {
        shared.log(.debug, domain, message(), file: file, line: line)
    }

    static func info(
        _ domain: Domain,
        _ message: @autoclosure () -> String,
        file: String = #file,
        line: Int = #line
    ) {
        shared.log(.info, domain, message(), file: file, line: line)
    }

    static func warning(
        _ domain: Domain,
        _ message: @autoclosure () -> String,
        file: String = #file,
        line: Int = #line
    ) {
        shared.log(.warning, domain, message(), file: file, line: line)
    }

    static func error(
        _ domain: Domain,
        _ message: @autoclosure () -> String,
        file: String = #file,
        line: Int = #line
    ) {
        shared.log(.error, domain, message(), file: file, line: line)
    }

    // MARK: - Private

    private static let dateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "HH:mm:ss.SSS"
        return f
    }()
}
