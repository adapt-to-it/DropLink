import SwiftUI

enum DLSpace {
    static let xs:  CGFloat = 4
    static let sm:  CGFloat = 8
    static let md:  CGFloat = 12
    static let lg:  CGFloat = 16
    static let xl:  CGFloat = 20
    static let xxl: CGFloat = 24

    static var cardPadding: CGFloat { 14 * DLTheme.densityScale }
    static var cardPaddingHero: CGFloat { 22 * DLTheme.densityScale }
    static var stackGap: CGFloat { 14 * DLTheme.densityScale }

    static let minHit: CGFloat = 44
}

enum DLRadius {
    static let xs: CGFloat = 8
    static let sm: CGFloat = 10
    static let md: CGFloat = 12
    static let lg: CGFloat = 14
    static let xl: CGFloat = 18
    static let card: CGFloat = 20
}
