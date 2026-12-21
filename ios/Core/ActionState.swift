import Foundation

/// Stato uniforme per azioni UI che dipendono da lavoro asincrono (FFI al core
/// Rust o CPU locale). Le view leggono un singolo `@Published` invece di
/// booleani sparsi, così rendering, rollback e logging restano coerenti.
enum ActionState<Value> {
    case idle
    case pending
    case confirmed(Value)
    case failed(reason: String)

    var isPending: Bool {
        if case .pending = self { return true }
        return false
    }

    var isFailed: Bool {
        if case .failed = self { return true }
        return false
    }
}
