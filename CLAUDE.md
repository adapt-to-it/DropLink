## Criterio di progetto
Scegli la soluzione con meno codice: una riga o un dead code in meno vale più di una funzione in più. Vale anche per i prompt che scrivi ai subagent.

## Commands

```bash
./scripts/build-ios.sh          # Rust → XCFramework → Xcode iOS
./desktop/build-mac.sh          # app Tauri universale → archivio Xcode
cd core && cargo check          # check rapido senza link
```

**Rilascio sugli store:** prima di compilare o pubblicare una versione (App Store, Microsoft Store, Google Play) leggi `docs/release.md`. Contiene comandi, ID e limiti noti. Se un rilascio rivela un passo nuovo o un errore, aggiorna quel file.

**Quando NON rilanciare gli script di build:** `build-ios.sh` serve solo a ricompilare il core Rust e rigenerare l'XCFramework. Se la modifica tocca solo file Swift (app/view model/view, entitlements, Info.plist, asset), il binario Rust precedente è ancora valido: usare direttamente Xcode (Cmd+R / Cmd+B) senza rilanciare lo script. Rilanciarlo solo quando cambia `core/**` o per richiesta esplicita dell'utente.

## Architettura

Qui non c'è una mappa dei file: invecchia. Ci sono solo i fatti che un `ls` non mostra.

Il core Rust (`core/`) è unico. Ogni piattaforma lo ospita in modo diverso:

| Piattaforma | Come ospita il core | Punto d'ingresso | Discovery | Porta HTTP |
|---|---|---|---|---|
| iOS | FFI in-process | `ios/Core/CoreManager.swift` | Swift (`DiscoveryManager`) | 8080 |
| Android | JNI: `core/src/jni_glue.rs` ↔ `android/core-bridge` (`JniCoreBridge.kt`) | `CoreLifecycleManager.kt` | Kotlin (`NsdDiscoveryManager`) | 8080 |
| Windows | app desktop Tauri (`desktop/`), chiama `droplink_core::api::*`; MSIX con `desktop/build-msix.sh` | `desktop/src-tauri/src/main.rs` | core (mdns-sd) | 7878 |
| macOS | la stessa app di Windows; bundle in `tauri.macos.conf.json`, archivio con `desktop/build-mac.sh` | `desktop/src-tauri/src/main.rs` | core (mdns-sd) | 7878 |
| Linux | la stessa app di Windows; il bundle deb/rpm/AppImage è in `tauri.linux.conf.json` | `desktop/src-tauri/src/main.rs` | core (mdns-sd) | 7878 |

`desktop/` è l'app Tauri unica per Windows, macOS e Linux: UI in `desktop/ui/`, comandi da `desktop/backend/`, differenze per sistema in `src/platform/`, config in `tauri.<platform>.conf.json`, file di pacchetto in `bundle/<platform>/`.

- Il core espone le funzioni `droplink_*` da `core/src/lib.rs` e `core/src/api/`. Gli eventi verso la UI passano da `event_bus.rs`.
- Le dichiarazioni FFI sono scritte a mano. Se aggiungi una funzione `droplink_*`, dichiarala in `ios/include/DropLinkCore.h` e in `jni_glue.rs` + `JniCoreBridge.kt`.
- Feature cargo del core: `local-network` (mdns-sd; Android compila senza), `dev-tuning` (`/api/dev/*`, solo build di prova).
- `web-server/` è il relay (`share.droplnk.app`), non un server di sviluppo. `web-server/src/bin/lan-cert/` emette i certificati LAN.

File generati e gitignored, con lo script che li produce:

| File | Script |
|---|---|
| `core/src/build_version.rs` | `scripts/version.sh` |
| `ios/Libs/DropLinkCore.xcframework` | `scripts/build-ios.sh` (device), `scripts/build-ios-sim.sh` (device + simulator) |
| `android/core-bridge/src/main/jniLibs/` | `scripts/build-android.sh` |
| `ios/BuildNumber.xcconfig` | `ios/scripts/set_build_number.sh` |

## Gotcha

- `#[cfg(target_os = "macos")]` esclude iOS → usare `target_vendor = "apple"`
- `tokio::fs::write_all` = spawn_blocking implicito per chunk → writer thread + BufWriter + channel su hot path
- `set_nodelay` non si propaga dal listener → impostarlo via `tap_io` su ogni socket accettato
- `build-ios.sh` ha una cache hash sulle `.a`: il rebuild dell'XCFramework è saltato se Rust non cambia
- `service_lifecycle` spegne mDNS/heartbeat/iroh (HTTP e QUIC accept solo per i trasferimenti Relay; su LAN la ricezione QUIC resta accesa per la ripresa del pull, vedi `accept_policy`) quando `transfer::register` emette `TransferStarted`. Al termine (`complete` con registry vuoto) riaccende i servizi base e ri-spawna gli accept loop via `server::respawn_*`. La policy gira su `std::thread` per evitare re-entrant panic con `block_on_with_qos`. Su iOS il Bonjour advertising/browsing vive in Swift (`DiscoveryManager`): il core emette `service_suspend_requested`/`service_resume_requested` via event_bus e `ContentViewModel` li inoltra a `DiscoveryManager.shared.suspendForTransfer()` / `resume()` con `Task { @MainActor in }`.
- `QuicTransport::accept_loop` NON chiude l'Endpoint al cancel — il transport è singleton (`OnceLock`) e deve restare vivo per il respawn del loop. Chiudere l'Endpoint al cancel rende il respawn inefficace (accept ritorna None immediatamente).

## Branch e PR

```
<platform>/<kind>/<slug>
platform: ios | mac | windows | linux | android | web | relay | core | release
kind:     feat | fix | patch | refactor | chore | perf
slug:     kebab-case breve
```

Il prefisso indica la **platform di impatto principale**, non un vincolo tecnico. Un PR `ios/feat/airdrop-unified` può toccare `core/`, `web/` e `ios/` se la feature lo richiede. `core/*` è riservato a refactor puramente tecnici senza consumer visibile.

- Un PR tocca tipicamente `core + web + <platform>` insieme — **non separare artificialmente** in più PR "per scope". Il prefisso branch segue la platform principale.
- `web/` è consumata da iOS (folder reference), desktop (Tauri resources), relay (filesystem diretto): modificare `web/` **non** richiede rebuild del core.
- `web-server/web/` (relay standalone) è cosa **diversa** da `web/` (UI link LAN) — non mescolare.
