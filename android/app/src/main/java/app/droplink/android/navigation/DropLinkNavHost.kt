package app.droplink.android.navigation

import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.slideOutVertically
import androidx.compose.ui.unit.IntOffset
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import app.droplink.android.data.TransferNavEvent
import app.droplink.android.ui.screens.compression.CompressionScreen
import app.droplink.android.ui.screens.errors.NoNetworkScreen
import app.droplink.android.ui.screens.history.ReceivedHistoryScreen
import app.droplink.android.ui.screens.home.HomeScreen
import app.droplink.android.ui.screens.receive.ReceiveScreen
import app.droplink.android.ui.screens.settings.SettingsScreen
import app.droplink.android.ui.screens.share.ShareScreen
import app.droplink.android.ui.screens.shareintent.ShareIntentScreen
import app.droplink.android.ui.screens.splash.SplashScreen
import app.droplink.android.ui.screens.transfer.TransferCompletedScreen
import app.droplink.android.ui.screens.transfer.TransferFailedScreen
import app.droplink.android.ui.screens.transfer.TransferProgressScreen
import app.droplink.android.ui.screens.waiting.WaitingTransferScreen

/**
 * Durata standard delle transizioni (ms).
 *
 * Mapping direzioni:
 * - Splash → Home: Splash slide-out verso l'alto, Home fade-in sotto
 * - Home ↔ Share: orizzontale, Share entra da destra ("swipe sinistra")
 * - Home ↔ Receive: orizzontale, Receive entra da sinistra ("swipe destra")
 * - Home ↔ Settings: verticale, Settings entra dall'alto ("scende dall'alto")
 * - Default per le altre route: slide orizzontale da destra (forward navigation)
 */
private const val NAV_ANIM_MS = 320

private val animSpec = tween<IntOffset>(durationMillis = NAV_ANIM_MS)

// Helpers — direzioni cardinali per slide horizontal/vertical full-screen
private fun slideInFromRight(): EnterTransition =
    slideInHorizontally(animSpec) { fullWidth -> fullWidth }

private fun slideOutToRight(): ExitTransition =
    slideOutHorizontally(animSpec) { fullWidth -> fullWidth }

private fun slideInFromLeft(): EnterTransition =
    slideInHorizontally(animSpec) { fullWidth -> -fullWidth }

private fun slideOutToLeft(): ExitTransition =
    slideOutHorizontally(animSpec) { fullWidth -> -fullWidth }

private fun slideInFromTop(): EnterTransition =
    slideInVertically(animSpec) { fullHeight -> -fullHeight }

private fun slideOutToTop(): ExitTransition =
    slideOutVertically(animSpec) { fullHeight -> -fullHeight }

private fun slideInFromBottom(): EnterTransition =
    slideInVertically(animSpec) { fullHeight -> fullHeight }

private fun slideOutToBottom(): ExitTransition =
    slideOutVertically(animSpec) { fullHeight -> fullHeight }

@Composable
fun DropLinkNavHost(
    router: NavRouterViewModel = hiltViewModel(),
) {
    val nav = rememberNavController()

    // Share sheet di sistema: l'app è aperta da `Intent.ACTION_SEND`.
    // `MainActivity` popola `PendingShareIntentRepository`; qui osserviamo il
    // flow e navighiamo alla schermata-ponte `ShareIntentScreen`. Vale sia per
    // cold start (dopo che lo Splash è uscito) sia per warm start. Gli URI NON
    // vengono consumati qui — è `ShareIntentViewModel` a farlo quando l'utente
    // sceglie un'azione.
    LaunchedEffect(Unit) {
        router.pendingShareUris.collect { uris ->
            if (uris == null) return@collect
            val currentRoute = nav.currentBackStackEntry?.destination?.route
            // Aspetta che lo Splash sia uscito: navighiamo solo da una
            // destinazione reale, evitando di sovrascrivere la startDestination.
            if (currentRoute == null || currentRoute == Screen.Splash.route) return@collect
            if (currentRoute == Screen.ShareIntent.route) return@collect
            nav.navigate(Screen.ShareIntent.route) {
                popUpTo(Screen.Home.route)
                launchSingleTop = true
            }
        }
    }

    // Link droplink://receive/... ad app aperta; il cold start passa dall'ingresso in Home.
    LaunchedEffect(Unit) {
        router.receiveLink.collect { link ->
            val currentRoute = nav.currentBackStackEntry?.destination?.route
            if (link == null || currentRoute == null || currentRoute == Screen.Splash.route) return@collect
            nav.navigate(Screen.Receive.route) {
                popUpTo(Screen.Home.route)
                launchSingleTop = true
            }
        }
    }

    LaunchedEffect(Unit) {
        router.transferEvents.collect { ev ->
            android.util.Log.i("NavHost", "transferEvent received: $ev — currentRoute=${nav.currentBackStackEntry?.destination?.route}")
            when (ev) {
                is TransferNavEvent.Started -> {
                    // popUpTo Home in modo da rimuovere la WaitingScreen (se
                    // presente) dallo stack: il sender va da waiting → progress
                    // senza dover premere back.
                    nav.navigate(Screen.TransferProgress.route(ev.transferId)) {
                        popUpTo(Screen.Home.route)
                    }
                }
                is TransferNavEvent.Completed -> {
                    nav.navigate(Screen.TransferCompleted.route(ev.transferId)) {
                        popUpTo(Screen.Home.route)
                    }
                }
                is TransferNavEvent.Failed -> {
                    nav.navigate(Screen.TransferFailed.route(ev.reason)) {
                        popUpTo(Screen.Home.route)
                    }
                }
                TransferNavEvent.Cancelled -> nav.popBackStack(Screen.Home.route, inclusive = false)
            }
        }
    }

    NavHost(
        navController = nav,
        startDestination = Screen.Splash.route,
        // Default per route che non specificano transizioni proprie:
        // forward navigation orizzontale da destra (es. ShareScreen).
        enterTransition = { slideInFromRight() },
        exitTransition = { slideOutToLeft() },
        popEnterTransition = { slideInFromLeft() },
        popExitTransition = { slideOutToRight() },
    ) {
        // Splash → Home: Splash slida a sinistra, Home entra da destra
        // (default del NavHost). popEnter/popExit n/a (non si torna mai allo splash).
        composable(
            route = Screen.Splash.route,
            exitTransition = { slideOutToLeft() },
        ) {
            SplashScreen(onReady = {
                nav.navigate(Screen.Home.route) {
                    popUpTo(Screen.Splash.route) { inclusive = true }
                }
            })
        }

        // Home: hub centrale. Le transizioni vere sono dichiarate dalle
        // schermate destinazione (Share/Receive/Settings) — l'enter/exit di
        // Home dipende da CHI sta entrando/uscendo, e Compose Navigation
        // sceglie le animazioni in base alla destinazione attiva.
        composable(
            route = Screen.Home.route,
            // Quando Home riappare dopo popBack da Share: Home rientra da sinistra
            // (perché Share era a destra di Home).
            popEnterTransition = {
                when (initialState.destination.route) {
                    Screen.Share.route -> slideInFromLeft()
                    Screen.Receive.route -> slideInFromRight()
                    Screen.Settings.route -> slideInFromBottom()
                    else -> slideInFromLeft()
                }
            },
            exitTransition = {
                when (targetState.destination.route) {
                    Screen.Share.route -> slideOutToLeft()
                    Screen.Receive.route -> slideOutToRight()
                    Screen.Settings.route -> slideOutToBottom()
                    else -> slideOutToLeft()
                }
            },
        ) {
            // Cold start dallo share sheet: lo Splash→Home non triggera una
            // nuova emissione del flow `pendingShareUris`, quindi controlliamo
            // qui all'ingresso in Home e dirottiamo a `ShareIntentScreen`.
            // Altrimenti reset standard dell'active share.
            LaunchedEffect(Unit) {
                if (router.pendingShareUris.value != null) {
                    nav.navigate(Screen.ShareIntent.route) {
                        popUpTo(Screen.Home.route)
                    }
                } else if (router.receiveLink.value != null) {
                    nav.navigate(Screen.Receive.route) { popUpTo(Screen.Home.route) }
                } else if (nav.currentDestination?.route == Screen.Home.route) {
                    // Dopo un process death il risultato del picker può aver già
                    // avviato una preparazione e navigato via: non va annullata.
                    router.clearActiveShare()
                }
            }

            HomeScreen(
                onOpenShare = { nav.navigate(Screen.Share.route) },
                onOpenReceive = { nav.navigate(Screen.Receive.route) },
                onOpenSettings = { nav.navigate(Screen.Settings.route) },
                onOpenHistory = { nav.navigate(Screen.ReceivedHistory.route) },
                onOpenWaiting = { nav.navigate(Screen.WaitingAccept.route) },
                onOpenPreparing = { nav.navigate(Screen.Compression.route) },
            )
        }

        // Home → Share: Share entra da destra. Al pop torna a destra.
        composable(
            route = Screen.Share.route,
            enterTransition = { slideInFromRight() },
            popExitTransition = { slideOutToRight() },
        ) {
            ShareScreen(
                onBack = { nav.popBackStack() },
                onCompress = { nav.navigate(Screen.Compression.route) },
                onTransferStart = { id -> nav.navigate(Screen.TransferProgress.route(id)) },
                onOpenSettings = { nav.navigate(Screen.Settings.route) },
            )
        }

        // Share sheet di sistema → ShareIntent: schermata-ponte. Entra da
        // destra (default-like), al pop torna a Home.
        composable(
            route = Screen.ShareIntent.route,
            enterTransition = { slideInFromRight() },
            popExitTransition = { slideOutToRight() },
        ) {
            ShareIntentScreen(
                onBack = {
                    // Scarta gli URI pendenti: senza questo, l'entry Home
                    // rivedrebbe `pendingShareUris != null` e ri-navigherebbe
                    // qui in loop.
                    router.discardPendingShareIntent()
                    nav.navigate(Screen.Home.route) {
                        popUpTo(Screen.Home.route) { inclusive = true }
                        launchSingleTop = true
                    }
                },
                // "Condividi direttamente": la pubblicazione è già partita nel
                // ShareIntentViewModel; apriamo ShareScreen sopra Home.
                onShareDirectly = {
                    nav.navigate(Screen.Share.route) {
                        popUpTo(Screen.Home.route)
                        launchSingleTop = true
                    }
                },
                // Invio a peer: il VM ha aperto il waiting (OutgoingRequest);
                // navighiamo alla WaitingScreen, il TransferRouter gestisce poi
                // progress/failed.
                onSentToPeer = {
                    nav.navigate(Screen.WaitingAccept.route) {
                        popUpTo(Screen.Home.route)
                        launchSingleTop = true
                    }
                },
            )
        }

        // Home → Receive: Receive entra da sinistra. Al pop torna a sinistra.
        composable(
            route = Screen.Receive.route,
            enterTransition = { slideInFromLeft() },
            popExitTransition = { slideOutToLeft() },
        ) {
            ReceiveScreen(
                onBack = { nav.popBackStack() },
                onTransferStart = { id -> nav.navigate(Screen.TransferProgress.route(id)) },
                onOpenHistory = { nav.navigate(Screen.ReceivedHistory.route) },
                onOpenSettings = { nav.navigate(Screen.Settings.route) },
            )
        }

        // Home → Settings: Settings scende dall'alto. Al pop risale all'alto.
        composable(
            route = Screen.Settings.route,
            enterTransition = { slideInFromTop() },
            popExitTransition = { slideOutToTop() },
        ) {
            SettingsScreen(onBack = { nav.popBackStack() })
        }

        // Compression: parte del flow share, slide da destra (default).
        composable(Screen.Compression.route) {
            CompressionScreen(
                onCancel = {
                    nav.navigate(Screen.Home.route) {
                        popUpTo(Screen.Home.route) { inclusive = false }
                        launchSingleTop = true
                    }
                },
                onCompleted = {
                    // Un esito arrivato dopo l'annullamento non riapre Share.
                    if (nav.currentDestination?.route != Screen.Compression.route) return@CompressionScreen
                    nav.navigate(Screen.Share.route) {
                        popUpTo(Screen.Home.route) { inclusive = false }
                        launchSingleTop = true
                    }
                },
            )
        }

        // WaitingAccept: full-screen di attesa accettazione lato sender.
        // Entra slide-in dal basso (verso l'alto); esce slide-out verso il
        // basso, sia che si vada avanti (a Progress) sia su pop (Annulla).
        composable(
            route = Screen.WaitingAccept.route,
            enterTransition = { slideInFromBottom() },
            exitTransition = { slideOutToBottom() },
            popEnterTransition = { slideInFromBottom() },
            popExitTransition = { slideOutToBottom() },
        ) {
            WaitingTransferScreen(
                onClosed = {
                    nav.popBackStack(Screen.Home.route, inclusive = false)
                },
            )
        }

        // TransferProgress/Completed/Failed — slide orizzontale coerente
        // (forward swipe da destra, pop verso destra).
        composable(
            route = Screen.TransferProgress.route,
            enterTransition = { slideInFromRight() },
            exitTransition = { slideOutToLeft() },
            popEnterTransition = { slideInFromLeft() },
            popExitTransition = { slideOutToRight() },
        ) { backStack ->
            val id = backStack.arguments?.getString("transferId").orEmpty()
            TransferProgressScreen(
                transferId = id,
                onCompleted = { tid ->
                    nav.navigate(Screen.TransferCompleted.route(tid)) {
                        popUpTo(Screen.Home.route)
                    }
                },
                onFailed = { reason ->
                    nav.navigate(Screen.TransferFailed.route(reason)) {
                        popUpTo(Screen.Home.route)
                    }
                },
                onCancel = { nav.popBackStack() },
            )
        }

        composable(
            route = Screen.TransferCompleted.route,
            enterTransition = { slideInFromRight() },
            popExitTransition = { slideOutToRight() },
        ) { backStack ->
            val id = backStack.arguments?.getString("transferId").orEmpty()
            TransferCompletedScreen(
                transferId = id,
                onDone = { nav.popBackStack(Screen.Home.route, inclusive = false) },
            )
        }

        composable(
            route = Screen.TransferFailed.route,
            enterTransition = { slideInFromRight() },
            popExitTransition = { slideOutToRight() },
        ) { backStack ->
            val reason = backStack.arguments?.getString("reason").orEmpty()
            TransferFailedScreen(
                reason = reason,
                onRetry = { nav.popBackStack() },
                onDismiss = { nav.popBackStack(Screen.Home.route, inclusive = false) },
            )
        }

        // ReceivedHistory: sotto-livello di Receive, slide da destra (default).
        composable(Screen.ReceivedHistory.route) {
            ReceivedHistoryScreen(onBack = { nav.popBackStack() })
        }

        composable(Screen.NoNetwork.route) {
            NoNetworkScreen(onRetry = { nav.popBackStack() })
        }
    }
}

