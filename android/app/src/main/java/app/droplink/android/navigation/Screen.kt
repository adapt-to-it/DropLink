package app.droplink.android.navigation

sealed class Screen(val route: String) {
    data object Splash : Screen("splash")
    data object Home : Screen("home")
    data object Share : Screen("share")
    /** Schermata-ponte aperta dallo share sheet di sistema (ACTION_SEND). */
    data object ShareIntent : Screen("share_intent")
    data object Receive : Screen("receive")
    data object Settings : Screen("settings")
    data object Compression : Screen("compression")
    data object WaitingAccept : Screen("transfer/waiting")
    data object TransferProgress : Screen("transfer/progress/{transferId}") {
        fun route(transferId: String) = "transfer/progress/$transferId"
    }
    data object TransferCompleted : Screen("transfer/completed/{transferId}") {
        fun route(transferId: String) = "transfer/completed/$transferId"
    }
    data object TransferFailed : Screen("transfer/failed/{reason}") {
        fun route(reason: String) = "transfer/failed/$reason"
    }
    data object ReceivedHistory : Screen("history")
    data object NoNetwork : Screen("error/no_network")
}
