package app.droplink.android.util

import kotlin.math.ln
import kotlin.math.pow

fun formatBytes(bytes: Long): String {
    if (bytes <= 0) return "0 B"
    val units = arrayOf("B", "kB", "MB", "GB", "TB")
    val digit = (ln(bytes.toDouble()) / ln(1024.0)).toInt().coerceAtMost(units.lastIndex)
    val value = bytes / 1024.0.pow(digit.toDouble())
    return "%.1f %s".format(value, units[digit])
}

/** Velocità in byte/s → `MB/s`, `kB/s` o `B/s`; `—` se sconosciuta. */
fun formatSpeed(bytesPerSecond: Long): String = when {
    bytesPerSecond <= 0 -> "—"
    bytesPerSecond > 1_000_000 -> "%.1f MB/s".format(bytesPerSecond / 1_000_000.0)
    bytesPerSecond > 1_000 -> "%.0f kB/s".format(bytesPerSecond / 1_000.0)
    else -> "%d B/s".format(bytesPerSecond)
}

/** Durata in secondi → `M:SS` o `H:MM:SS`. */
fun formatDuration(seconds: Long): String {
    val s = seconds.coerceAtLeast(0)
    return if (s < 3600) "%d:%02d".format(s / 60, s % 60)
    else "%d:%02d:%02d".format(s / 3600, (s % 3600) / 60, s % 60)
}
