// TransferWidgetBundle.swift
// Entry point del Widget Extension che gestisce la Live Activity di DropLink.
// Il bundle contiene solo la Live Activity configuration (nessun widget home screen).

import WidgetKit
import SwiftUI

@main
struct TransferWidgetBundle: WidgetBundle {
    var body: some Widget {
        TransferLiveActivityWidget()
    }
}
