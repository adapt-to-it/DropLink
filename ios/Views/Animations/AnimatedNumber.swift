import SwiftUI

struct AnimatedNumber: View, Animatable {
    var value: Double
    var font: Font = DLFont.mono(46, weight: .bold)
    var color: Color = DLColor.text
    var format: (Double) -> String = { "\(Int($0))" }

    var animatableData: Double {
        get { value }
        set { value = newValue }
    }

    var body: some View {
        Text(format(value))
            .font(font)
            .foregroundStyle(color)
            .monospacedDigit()
    }
}

