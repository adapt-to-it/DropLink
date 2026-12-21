package app.droplink.android.ui

import androidx.annotation.StringRes
import it.adaptit.droplink.R

/**
 * Testo di errore per un codice stabile del core (tabella in core/src/error_code.rs).
 * Un codice sconosciuto o null mostra la frase di `error`.
 */
@StringRes
fun errorTextRes(code: String?): Int = when (code) {
    "cancelled_by_sender" -> R.string.error_cancelled_by_sender
    "cancelled_by_receiver" -> R.string.error_cancelled_by_receiver
    "cancelled_by_user" -> R.string.error_cancelled_by_user
    "connection_lost" -> R.string.error_connection_lost
    "disk_full" -> R.string.error_disk_full
    "write_failed" -> R.string.error_write_failed
    "file_unavailable" -> R.string.error_file_unavailable
    "peer_unreachable" -> R.string.error_peer_unreachable
    "incomplete" -> R.string.error_incomplete
    "no_files" -> R.string.error_no_files
    "password_required" -> R.string.error_password_required
    "closed_by_local_transfer" -> R.string.error_closed_by_local_transfer
    "relay_unreachable" -> R.string.error_relay_unreachable
    "network" -> R.string.error_network
    "network_error" -> R.string.error_network_error
    "too_many_files" -> R.string.error_too_many_files
    "relay_busy" -> R.string.error_relay_busy
    "rate_limited" -> R.string.error_rate_limited
    "sender_mismatch" -> R.string.error_sender_mismatch
    "unsupported_version" -> R.string.error_unsupported_version
    "password_not_applied" -> R.string.error_password_not_applied
    "connection" -> R.string.error_connection
    "invalid_code" -> R.string.error_invalid_code
    "not_found" -> R.string.error_not_found
    "gone" -> R.string.error_gone
    "wrong_password" -> R.string.error_wrong_password
    "relay_unconfigured" -> R.string.error_relay_unconfigured
    "invalid_response" -> R.string.error_invalid_response
    "busy" -> R.string.error_busy
    "unreachable" -> R.string.error_unreachable
    "not_connected" -> R.string.error_not_connected
    "not_running" -> R.string.error_not_running
    "rejected" -> R.string.error_rejected
    "request_expired" -> R.string.error_request_expired
    "file_not_found" -> R.string.error_file_not_found
    "invalid_setting" -> R.string.error_invalid_setting
    "compression_failed" -> R.string.error_compression_failed
    "receiving_disabled" -> R.string.error_receiving_disabled
    "too_large" -> R.string.error_too_large
    else -> R.string.error_error
}
