// LiveActivityAttributes.swift
// Definisce i tipi condivisi tra l'app principale e il Widget Extension
// per mostrare il progresso dei trasferimenti come Live Activity su
// lockscreen e Dynamic Island (iOS 16.1+).
//
// Questo file è incluso sia nel target DropLinkiOS che in DropLinkTransferWidget.
// NON importare framework che non siano disponibili in entrambi i contesti.

import ActivityKit
import Foundation

/// Attributi statici della Live Activity (non cambiano per tutta la durata).
struct TransferActivityAttributes: ActivityAttributes {

    /// Dati che cambiano durante il trasferimento (aggiornati via activity.update).
    struct ContentState: Codable, Hashable {
        /// Percentuale completamento 0.0–1.0
        var progress: Double
        /// Velocità corrente in byte/s
        var speedBps: UInt64
        /// Tempo stimato al completamento (nil = sconosciuto)
        var etaSecs: UInt64?
        /// Byte trasferiti
        var bytesTransferred: UInt64
        /// Dimensione totale (nil = sconosciuta)
        var totalBytes: UInt64?
        /// Stato testuale breve ("In corso", "Completato", "Errore")
        var statusText: String
    }

    /// Nome del file in trasferimento (immutabile — fa parte degli attributi statici)
    var filename: String
    /// true = invio, false = ricezione
    var isUpload: Bool
    /// Nome del peer (opzionale, es. "iPhone di Marco")
    var peerName: String?
}
