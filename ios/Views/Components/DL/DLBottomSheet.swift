// DLBottomSheet.swift
// Bottom sheet globale riusabile. Un singolo Host piazzato a livello root
// dell'app osserva un presenter condiviso; qualsiasi view può chiamare
// `presenter.present { MyContent() }` / `.dismiss()` per mostrare un sheet
// con backdrop blur + dim, fade-in indipendente dallo slide-up della card.
//
// Pattern: il wrapping con ViewModifier in-place soffriva di anchor-identity
// instabile sulla prima comparsa (transitions attive solo in chiusura). Un
// host globale con @StateObject ha lifecycle indipendente dal parent: il
// suo `if presenter.isPresented` ha identità stabile e le `.transition()`
// figlie si attivano in entrambe le direzioni.
import SwiftUI
import UIKit

// MARK: - Presenter (singleton globale)

final class DLSheetPresenter: ObservableObject {
    static let shared = DLSheetPresenter()

    @Published fileprivate(set) var isPresented: Bool = false
    @Published fileprivate(set) var content: AnyView? = nil
    @Published fileprivate(set) var style: DLBottomSheetStyle = .default
    fileprivate var onDismiss: (() -> Void)? = nil

    private init() {}

    /// `onDismiss` viene invocato SOLO quando lo sheet viene chiuso dall'utente
    /// tramite backdrop tap (o altro gesto di dismiss). Chiamate esplicite a
    /// `dismiss()` dal codice presentante non lo invocano.
    func present<V: View>(
        style: DLBottomSheetStyle = .default,
        onDismiss: (() -> Void)? = nil,
        @ViewBuilder _ content: () -> V
    ) {
        self.content = AnyView(content())
        self.style = style
        self.onDismiss = onDismiss
        withAnimation(.easeOut(duration: 0.22)) {
            self.isPresented = true
        }
    }

    func dismiss() {
        onDismiss = nil
        withAnimation(.easeOut(duration: 0.22)) {
            self.isPresented = false
        }
    }

    fileprivate func dismissFromBackdrop() {
        let cb = onDismiss
        onDismiss = nil
        withAnimation(.easeOut(duration: 0.22)) {
            self.isPresented = false
        }
        cb?()
    }
}

// MARK: - Style (parametri tunable)

struct DLBottomSheetStyle {
    var backdropDim: Double = 0.25
    var blurStyle: UIBlurEffect.Style = .systemThinMaterialDark
    var blurIntensity: CGFloat = 0.5
    var cornerRadius: CGFloat = 24
    var horizontalPadding: CGFloat = 22
    var topPadding: CGFloat = 14
    var bottomPadding: CGFloat = 40
    var showDragIndicator: Bool = true
    var dismissOnBackdropTap: Bool = true

    static let `default` = DLBottomSheetStyle()
}

// MARK: - Host (piazzare una sola volta al root dell'app)

struct DLBottomSheetHost: View {
    @ObservedObject private var presenter = DLSheetPresenter.shared

    var body: some View {
        ZStack(alignment: .bottom) {
            if presenter.isPresented {
                // Backdrop: fade-in in place
                ZStack {
                    DLVisualEffectBlur(
                        style: presenter.style.blurStyle,
                        intensity: presenter.style.blurIntensity
                    )
                    Color.black.opacity(presenter.style.backdropDim)
                }
                .ignoresSafeArea()
                .contentShape(Rectangle())
                .onTapGesture {
                    if presenter.style.dismissOnBackdropTap { presenter.dismissFromBackdrop() }
                }
                .transition(.opacity)
                .zIndex(0)

                // Card: slide-up
                VStack(alignment: .leading, spacing: 16) {
                    if presenter.style.showDragIndicator {
                        Capsule()
                            .fill(Color.white.opacity(0.22))
                            .frame(width: 36, height: 4)
                            .frame(maxWidth: .infinity, alignment: .center)
                    }
                    presenter.content
                }
                .padding(.horizontal, presenter.style.horizontalPadding)
                .padding(.top, presenter.style.topPadding)
                .padding(.bottom, presenter.style.bottomPadding)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    DLRoundedCornersShape(radius: presenter.style.cornerRadius, corners: [.topLeft, .topRight])
                        .fill(DLColor.bgTop)
                        .ignoresSafeArea(edges: .bottom)
                )
                .overlay(
                    DLRoundedCornersShape(radius: presenter.style.cornerRadius, corners: [.topLeft, .topRight])
                        .stroke(DLColor.hairlineHi, lineWidth: 0.5)
                        .ignoresSafeArea(edges: .bottom)
                )
                .shadow(color: .black.opacity(0.5), radius: 30, y: -8)
                .transition(.move(edge: .bottom))
                .zIndex(1)
            }
        }
        .allowsHitTesting(presenter.isPresented)
    }
}

// MARK: - Visual effect blur con intensity custom

struct DLVisualEffectBlur: UIViewRepresentable {
    let style: UIBlurEffect.Style
    var intensity: CGFloat = 1.0

    func makeUIView(context: Context) -> UIVisualEffectView {
        let v = UIVisualEffectView(effect: nil)
        context.coordinator.animator = UIViewPropertyAnimator(duration: 1, curve: .linear) {
            v.effect = UIBlurEffect(style: style)
        }
        context.coordinator.animator?.fractionComplete = intensity
        return v
    }
    func updateUIView(_ uiView: UIVisualEffectView, context: Context) {
        context.coordinator.animator?.fractionComplete = intensity
    }
    func makeCoordinator() -> Coordinator { Coordinator() }
    class Coordinator {
        var animator: UIViewPropertyAnimator?
        deinit { animator?.stopAnimation(true) }
    }
}

// MARK: - Rounded corners shape (compat iOS < 16)

struct DLRoundedCornersShape: Shape {
    let radius: CGFloat
    let corners: UIRectCorner
    func path(in rect: CGRect) -> Path {
        let p = UIBezierPath(
            roundedRect: rect,
            byRoundingCorners: corners,
            cornerRadii: CGSize(width: radius, height: radius)
        )
        return Path(p.cgPath)
    }
}
