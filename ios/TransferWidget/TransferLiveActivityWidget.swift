// TransferLiveActivityWidget.swift
// SwiftUI views per la Live Activity di DropLink su lockscreen e Dynamic Island.
//
// Layout:
// - Lockscreen / StandBy: barra progresso + velocità + ETA
// - Dynamic Island compact leading: icona direzione trasferimento
// - Dynamic Island compact trailing: percentuale
// - Dynamic Island expanded: vista completa con progress bar
// - Dynamic Island minimal: icona + percentuale condensata

import ActivityKit
import WidgetKit
import SwiftUI

// MARK: - Widget principale

struct TransferLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: TransferActivityAttributes.self) { context in
            // Lockscreen / StandBy view
            LockscreenView(context: context)
        } dynamicIsland: { context in
            DynamicIsland {
                // Expanded (quando l'utente preme a lungo sulla Dynamic Island)
                DynamicIslandExpandedRegion(.leading) {
                    ExpandedLeadingView(context: context)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    ExpandedTrailingView(context: context)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    ExpandedBottomView(context: context)
                }
            } compactLeading: {
                CompactLeadingView(context: context)
            } compactTrailing: {
                CompactTrailingView(context: context)
            } minimal: {
                MinimalView(context: context)
            }
            .widgetURL(URL(string: "droplink://transfer"))
        }
    }
}

// MARK: - Lockscreen View

struct LockscreenView: View {
    let context: ActivityViewContext<TransferActivityAttributes>

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            // Header: icona + nome file + stato
            HStack(spacing: 10) {
                Image(systemName: context.attributes.isUpload ? "arrow.up.circle.fill" : "arrow.down.circle.fill")
                    .font(.title2)
                    .foregroundColor(context.attributes.isUpload ? .blue : .green)

                VStack(alignment: .leading, spacing: 2) {
                    Text(context.attributes.filename)
                        .font(.subheadline)
                        .fontWeight(.semibold)
                        .lineLimit(1)
                    // Dati vecchi (app sospesa o trasferimento fermo): niente velocità ed ETA congelati.
                    Text(context.isStale ? String(localized: "In attesa…") : context.state.statusText)
                        .font(.caption)
                        .foregroundColor(.secondary)
                        .contentTransition(.identity)
                }

                Spacer()

                Text("\(Int(context.state.progress * 100))%")
                    .font(.title3)
                    .fontWeight(.bold)
                    .monospacedDigit()
                    .contentTransition(.identity)
            }

            // Barra progresso
            ProgressView(value: context.state.progress)
                .progressViewStyle(.linear)
                .tint(context.attributes.isUpload ? .blue : .green)
                .animation(.none, value: context.state.progress)

            // Footer: velocità + ETA
            if !context.isStale { HStack {
                Text(formatSpeed(context.state.speedBps))
                    .font(.caption)
                    .foregroundColor(.secondary)
                    .monospacedDigit()
                    .contentTransition(.identity)

                Spacer()

                if let eta = context.state.etaSecs, eta > 0 {
                    Text("~\(formatETA(eta))")
                        .font(.caption)
                        .foregroundColor(.secondary)
                        .contentTransition(.identity)
                }
            } }
        }
        .padding(16)
        .animation(.none, value: context.state.progress)
        .animation(.none, value: context.state.speedBps)
        .animation(.none, value: context.state.etaSecs)
    }
}

// MARK: - Dynamic Island Views

struct CompactLeadingView: View {
    let context: ActivityViewContext<TransferActivityAttributes>

    var body: some View {
        Image(systemName: context.attributes.isUpload ? "arrow.up.circle.fill" : "arrow.down.circle.fill")
            .foregroundColor(context.attributes.isUpload ? .blue : .green)
            .font(.system(size: 14))
    }
}

struct CompactTrailingView: View {
    let context: ActivityViewContext<TransferActivityAttributes>

    var body: some View {
        Text("\(Int(context.state.progress * 100))%")
            .font(.caption2)
            .fontWeight(.semibold)
            .monospacedDigit()
            .foregroundColor(.white)
            .contentTransition(.identity)
    }
}

struct MinimalView: View {
    let context: ActivityViewContext<TransferActivityAttributes>

    var body: some View {
        // Icona che comunica direzione + progresso tramite colore
        ZStack {
            Circle()
                .trim(from: 0, to: context.state.progress)
                .stroke(
                    context.attributes.isUpload ? Color.blue : Color.green,
                    style: StrokeStyle(lineWidth: 2, lineCap: .round)
                )
                .rotationEffect(.degrees(-90))
                .padding(2)
                .animation(.none, value: context.state.progress)

            Image(systemName: context.attributes.isUpload ? "arrow.up" : "arrow.down")
                .font(.system(size: 8, weight: .bold))
                .foregroundColor(context.attributes.isUpload ? .blue : .green)
        }
    }
}

struct ExpandedLeadingView: View {
    let context: ActivityViewContext<TransferActivityAttributes>

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: context.attributes.isUpload ? "arrow.up.circle.fill" : "arrow.down.circle.fill")
                .foregroundColor(context.attributes.isUpload ? .blue : .green)
                .font(.title3)
            Text(context.attributes.isUpload ? String(localized: "Invio") : String(localized: "Ricezione"))
                .font(.caption)
                .foregroundColor(.secondary)
        }
    }
}

struct ExpandedTrailingView: View {
    let context: ActivityViewContext<TransferActivityAttributes>

    var body: some View {
        VStack(alignment: .trailing) {
            Text("\(Int(context.state.progress * 100))%")
                .font(.headline)
                .fontWeight(.bold)
                .monospacedDigit()
                .contentTransition(.identity)
            Text(context.isStale ? String(localized: "In attesa…") : formatSpeed(context.state.speedBps))
                .font(.caption2)
                .foregroundColor(.secondary)
                .monospacedDigit()
                .contentTransition(.identity)
        }
        .animation(.none, value: context.state.progress)
        .animation(.none, value: context.state.speedBps)
    }
}

struct ExpandedBottomView: View {
    let context: ActivityViewContext<TransferActivityAttributes>

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(context.attributes.filename)
                .font(.subheadline)
                .fontWeight(.medium)
                .lineLimit(1)

            ProgressView(value: context.state.progress)
                .progressViewStyle(.linear)
                .tint(context.attributes.isUpload ? .blue : .green)
                .animation(.none, value: context.state.progress)

            if !context.isStale, let eta = context.state.etaSecs, eta > 0 {
                Text(String(format: String(localized: "Tempo rimasto: ~%@"), formatETA(eta)))
                    .font(.caption2)
                    .foregroundColor(.secondary)
                    .contentTransition(.identity)
            }
        }
        .padding(.bottom, 4)
        .animation(.none, value: context.state.progress)
        .animation(.none, value: context.state.etaSecs)
    }
}

// MARK: - Format helpers (locali — Widget Extension è processo separato, logica allineata a FormatHelpers)

private func formatSpeed(_ bps: UInt64) -> String {
    if bps == 0 { return "—" }
    let kb: UInt64 = 1024
    let mb = kb * 1024
    let gb = mb * 1024
    if bps >= gb  { return String(format: "%.1f GB/s", Double(bps) / Double(gb)) }
    if bps >= mb  { return String(format: "%.1f MB/s", Double(bps) / Double(mb)) }
    if bps >= kb  { return String(format: "%.0f KB/s", Double(bps) / Double(kb)) }
    return "\(bps) B/s"
}

private func formatETA(_ seconds: UInt64) -> String {
    if seconds == 0 { return "< 1s" }
    if seconds < 60 { return "\(seconds)s" }
    if seconds < 3600 {
        let m = seconds / 60
        let s = seconds % 60
        return s > 0 ? "\(m)m \(s)s" : "\(m)m"
    }
    let h = seconds / 3600
    let m = (seconds % 3600) / 60
    return m > 0 ? "\(h)h \(m)m" : "\(h)h"
}
