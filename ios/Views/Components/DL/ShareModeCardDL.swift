import SwiftUI

/// Wrapper espandibile DL per le card mode (Locale/Remoto in Share+Receive).
/// Header tappabile + chevron rotante + content collassabile.
struct ShareModeCardDL<Content: View>: View {
    let title: String
    let icon: DLIcon
    let isExpanded: Bool
    let isCollapsible: Bool
    let onTap: () -> Void
    var trailingChip: AnyView? = nil
    @ViewBuilder var content: () -> Content

    init(
        title: String,
        icon: DLIcon,
        isExpanded: Bool,
        isCollapsible: Bool = true,
        onTap: @escaping () -> Void = {},
        trailingChip: AnyView? = nil,
        @ViewBuilder content: @escaping () -> Content
    ) {
        self.title = title
        self.icon = icon
        self.isExpanded = isExpanded
        self.isCollapsible = isCollapsible
        self.onTap = onTap
        self.trailingChip = trailingChip
        self.content = content
    }

    /// Una card non-collapsible è sempre espansa, evidenziata accent e senza chevron.
    private var effectivelyExpanded: Bool { isCollapsible ? isExpanded : true }

    var body: some View {
        GlassCard(
            tint: effectivelyExpanded ? .accent : .neutral,
            active: effectivelyExpanded
        ) {
            VStack(spacing: 14) {
                header
                if effectivelyExpanded {
                    Rectangle().fill(DLColor.hairline).frame(height: 0.5)
                    content()
                        .transition(.opacity.combined(with: .scale(scale: 0.98, anchor: .top)))
                }
            }
        }
    }

    @ViewBuilder
    private var header: some View {
        if isCollapsible {
            Button(action: onTap) {
                headerRow
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        } else {
            headerRow
        }
    }

    private var headerRow: some View {
        HStack(spacing: 10) {
            icon.view(size: 16, color: DLColor.accent, stroke: 2)
            Text(title)
                .font(DLFont.mono(11, weight: .bold))
                .tracking(1.6)
                .foregroundStyle(DLColor.text)
            if let trailingChip { trailingChip }
            Spacer()
            if isCollapsible {
                DLIcon.chevronRight.view(size: 16, color: DLColor.textDim)
                    .rotationEffect(.degrees(isExpanded ? 90 : 0))
            }
        }
    }
}
