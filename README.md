<p align="center"><img src="images/1x/logo-stilizzato.png" alt="DropLink" width="96"></p>

# DropLink

Share files between your devices and with anyone, without a cloud account.
On the same network, devices find each other and transfer directly. Elsewhere, DropLink gives you a
link that opens in any browser.

| Platform | Get it |
|---|---|
| macOS | [App Store](https://apps.apple.com/app/droplink/id6744749117?mt=12) |
| iOS, iPadOS | [App Store](https://apps.apple.com/app/droplink/id6744749117) |
| Android | `.apk` on [Releases](../../releases); in testing on Google Play |
| Windows | [Microsoft Store](https://apps.microsoft.com/detail/9ndjb6t120sd) |
| Linux | `.deb`, `.rpm` and AppImage on [Releases](../../releases) |

The receiver needs no app: a browser is enough.

## How it works

- **Local network.** Devices announce themselves with mDNS (Bonjour) and serve files over
  HTTP and QUIC, straight from one to the other. No Internet connection is needed.
- **Remote, app to app.** The two apps connect with [iroh](https://iroh.computer): a direct
  QUIC connection, encrypted end to end, with NAT traversal. The relay only helps them meet and
  carries the traffic when a direct path is not possible.
- **Remote, to a browser.** The relay (`share.droplnk.app`) fetches the file from the sender and
  serves it to the browser over HTTPS. The relay does not store files, but in this mode it
  handles their content in transit. A password can protect the link.

## Repository layout

| Path | What it is |
|---|---|
| `core/` | Rust core shared by every app: discovery, transfer, local server, remote client |
| `ios/` | iOS app, in Swift |
| `android/` | Android app, Kotlin and Jetpack Compose, calling the core through JNI |
| `desktop/` | Desktop app for **macOS, Windows and Linux**, built with Tauri |
| `web/` | Web page served to browsers on the local network |
| `web-server/` | Relay server behind `share.droplnk.app`, and its deployment |
| `scripts/` | Build and release scripts |

[CLAUDE.md](CLAUDE.md) explains how each platform hosts the core, and lists the gotchas.

## Building

You need [Rust](https://rustup.rs) (stable). Then, per platform:

| Platform | Requirements | Command |
|---|---|---|
| macOS | Node.js, pnpm, Xcode command line tools | `pnpm install` and `pnpm tauri dev` in `desktop/` |
| iOS | Xcode 26 | `./scripts/build-ios.sh` (or `build-ios-sim.sh` for the simulator) |
| Android | JDK 17, Android SDK and NDK, `cargo install cargo-ndk` | `./scripts/build-android.sh`, then `./gradlew assembleDebug` in `android/` |
| Windows | Node.js, pnpm, Visual Studio Build Tools | `pnpm install` and `pnpm tauri dev` in `desktop/` |
| Linux | Node.js, pnpm, and the packages below | `./scripts/build-linux.sh` |

Linux packages (Debian and Ubuntu names):
`libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libdbus-1-dev`.

Core tests:

```bash
cd core && cargo test --features local-network
```

Signing and store uploads run in CI from a version tag: see [docs/release.md](docs/release.md).

## Contributing and security

- [CONTRIBUTING.md](CONTRIBUTING.md): how to propose a change.
- [SECURITY.md](SECURITY.md): how to report a vulnerability privately.

## License

[Apache License 2.0](LICENSE). The DropLink name and logo are not covered by the license: forks
must use a different name and icon.
