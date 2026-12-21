import SwiftUI

/// Modello unico per le notifiche in-app (avvisi inline non bloccanti).
/// Sostituisce alert/popup di sistema usati per messaggi non critici.
struct InAppNotice: Identifiable, Equatable {
    let id = UUID()
    let tone: InlineBanner.Tone
    let icon: DLIcon
    let title: String
    let message: String
    /// Se > 0, la notifica si auto-dismissa dopo `autoDismissAfter` secondi.
    /// 0 = persiste fino a tap su close.
    let autoDismissAfter: TimeInterval
    /// Pulsante opzionale sotto il messaggio (es. "Apri Impostazioni").
    var action: (label: String, run: () -> Void)? = nil

    static func == (lhs: InAppNotice, rhs: InAppNotice) -> Bool { lhs.id == rhs.id }

    static func error(_ message: String, title: String = String(localized: "Errore")) -> InAppNotice {
        InAppNotice(tone: .danger, icon: .alert, title: title, message: message, autoDismissAfter: 0)
    }
    static func warn(_ message: String, title: String = String(localized: "Attenzione")) -> InAppNotice {
        InAppNotice(tone: .warn, icon: .alert, title: title, message: message, autoDismissAfter: 0)
    }
    static func info(_ message: String, title: String, autoDismiss: TimeInterval = 4) -> InAppNotice {
        InAppNotice(tone: .info, icon: .info, title: title, message: message, autoDismissAfter: autoDismiss)
    }
}

extension View {
    /// Aggiunge un'area notifica in-app sotto la view (tipicamente
    /// applicata all'`AppHeader` per posizionare il banner subito sotto
    /// l'header condiviso).
    func withInAppNotice(_ notice: Binding<InAppNotice?>) -> some View {
        VStack(spacing: 0) {
            self
            InAppNoticeArea(notice: notice)
        }
    }
}

/// Area notifica in-app: card stile InlineBanner con bottone close,
/// animazione di entrata/uscita e auto-dismiss opzionale.
/// Da posizionare nel VStack della view subito sotto l'header condiviso.
struct InAppNoticeArea: View {
    @Binding var notice: InAppNotice?

    var body: some View {
        Group {
            if let notice {
                HStack(alignment: .top, spacing: 12) {
                    notice.icon.view(size: 20, color: notice.tone.color, stroke: 1.9)
                        .padding(.top, 2)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(notice.title)
                            .font(DLFont.display(14, weight: .semibold))
                            .foregroundStyle(DLColor.text)
                        Text(notice.message)
                            .font(DLFont.display(12.5))
                            .foregroundStyle(DLColor.textDim)
                            .lineSpacing(2)
                            .fixedSize(horizontal: false, vertical: true)
                        if let action = notice.action {
                            Button(action.label, action: action.run)
                                .font(DLFont.display(12.5, weight: .semibold))
                                .foregroundStyle(notice.tone.color)
                                .padding(.top, 2)
                        }
                    }
                    Spacer(minLength: 8)
                    Button {
                        withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
                            self.notice = nil
                        }
                    } label: {
                        DLIcon.x.view(size: 14, color: DLColor.textDim, stroke: 1.8)
                            .frame(width: 28, height: 28)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(String(localized: "Chiudi avviso"))
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: DLRadius.lg)
                        .fill(notice.tone.color.opacity(0.08))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: DLRadius.lg)
                        .strokeBorder(notice.tone.color.opacity(0.25), lineWidth: 0.5)
                )
                .padding(.horizontal, 16)
                .padding(.top, 6)
                .transition(.asymmetric(
                    insertion: .opacity.combined(with: .move(edge: .top)),
                    removal: .opacity.combined(with: .move(edge: .top))
                ))
                .onAppear {
                    guard notice.autoDismissAfter > 0 else { return }
                    let id = notice.id
                    let delay = notice.autoDismissAfter
                    DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
                        if self.notice?.id == id {
                            withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
                                self.notice = nil
                            }
                        }
                    }
                }
            }
        }
        .animation(.spring(response: 0.35, dampingFraction: 0.85), value: notice?.id)
    }
}
