import SwiftUI

/// Mapping nominale dei simboli del prototipo (path-based) → SF Symbols reali.
enum DLIcon: String {
    case bolt, share, download, upload
    case lock, unlock, check, x, qr
    case file, folder
    case laptop, phone, tablet, desktop, device
    case globe, wifi, radio
    case info, alert, bell
    case shield, cert, key
    case chevronRight, chevronLeft, chevronDown
    case plus, copy, trash, send
    case search, history, inbox
    case image, camera, eye
    case settings, server, keyboard
    case externalLink

    var systemName: String {
        switch self {
        case .bolt:          return "bolt.fill"
        case .share:         return "square.and.arrow.up"
        case .download:      return "arrow.down.to.line"
        case .upload:        return "arrow.up.to.line"
        case .lock:          return "lock.fill"
        case .unlock:        return "lock.open.fill"
        case .check:         return "checkmark"
        case .x:             return "xmark"
        case .qr:            return "qrcode"
        case .file:          return "doc.fill"
        case .folder:        return "folder.fill"
        case .laptop:        return "laptopcomputer"
        case .phone:         return "iphone"
        case .tablet:        return "ipad"
        case .desktop:       return "desktopcomputer"
        case .device:        return "iphone"
        case .globe:         return "globe"
        case .wifi:          return "wifi"
        case .radio:         return "dot.radiowaves.left.and.right"
        case .info:          return "info.circle"
        case .alert:         return "exclamationmark.triangle.fill"
        case .bell:          return "bell.fill"
        case .shield:        return "lock.shield.fill"
        case .cert:          return "checkmark.seal.fill"
        case .key:           return "key.fill"
        case .chevronRight:  return "chevron.right"
        case .chevronLeft:   return "chevron.left"
        case .chevronDown:   return "chevron.down"
        case .plus:          return "plus"
        case .copy:          return "doc.on.doc"
        case .trash:         return "trash"
        case .send:          return "paperplane.fill"
        case .search:        return "magnifyingglass"
        case .history:       return "clock.arrow.circlepath"
        case .inbox:         return "tray"
        case .image:         return "photo"
        case .camera:        return "camera"
        case .eye:           return "eye"
        case .settings:      return "gearshape"
        case .server:        return "server.rack"
        case .keyboard:      return "keyboard"
        case .externalLink:  return "arrow.up.right.square"
        }
    }

    /// Helper compatibile con la firma del prototipo `icon.view(size:color:stroke:)`.
    /// `stroke` è ignorato — SF Symbols hanno il proprio weight.
    func view(size: CGFloat = 20, color: Color = .white, stroke: CGFloat = 1.7) -> some View {
        Image(systemName: systemName)
            .resizable()
            .aspectRatio(contentMode: .fit)
            .foregroundStyle(color)
            .frame(width: size, height: size)
    }
}
