# DropLink Android

App nativa Android (Kotlin + Jetpack Compose + Material 3).

`CoreBridge` è sempre `JniCoreBridge`: richiede `libdroplink_core.so` in jniLibs (generata da `scripts/build-android.sh`).

## Setup

Requisiti:
- **JDK 17** (il minimo richiesto da Android Gradle Plugin 9, lo stesso usato in CI)
- **Android Studio Iguana** o successivo (oppure command-line `sdkmanager`)
- **Android SDK** API 34, build-tools 34.0.0
- **NDK r26+** (build del core nativo)
- **cargo-ndk** (`cargo install cargo-ndk`) e target Rust (`rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`)

```bash
# Da android/
./gradlew assembleDebug                  # build APK debug
./gradlew installDebug                   # installa su device collegato
./gradlew :app:dependencies              # verifica dependency tree
```

Build core nativo:
```bash
# Dalla radice del repo
./scripts/build-android.sh               # release, tutti gli ABI → core-bridge/src/main/jniLibs/
./scripts/build-android.sh --debug       # debug
./scripts/build-android.sh --abi arm64-v8a   # solo arm64
```

Per generare il wrapper la prima volta (richiede gradle installato):
```bash
gradle wrapper --gradle-version 9.9.3
```

## Struttura

```
app/                          # Application module
  src/main/
    java/app/droplink/android/
      MainActivity.kt
      DropLinkApp.kt          # Hilt application class
      data/                   # Repository layer
      di/                     # Hilt modules
      navigation/             # Sealed Screen + NavHost
      ui/
        theme/                # DLColors, DLFonts, DLTypography, Theme
        components/           # Componenti riusabili (GlassCard, RingProgress, ...)
        screens/              # 10 schermate (splash/home/share/receive/...)
      util/                   # Format helpers
core-bridge/                  # JNI wrapper Kotlin → Rust core
  src/main/jniLibs/           # popolata da scripts/build-android.sh (gitignored)
    arm64-v8a/libdroplink_core.so
    armeabi-v7a/libdroplink_core.so
    x86_64/libdroplink_core.so
  src/main/java/app/droplink/corebridge/
    CoreBridge.kt             # interface
    CoreModels.kt             # dati condivisi (PeerInfo, CoreEvent, ...)
    JniCoreBridge.kt          # implementazione FFI
    NsdDiscoveryManager.kt    # wrapper Bonjour Android per discovery LAN
```

## Convenzioni

- **MVVM**: ogni screen ha un `ViewModel` Hilt-injected, espone `StateFlow<UiState>`.
- **Single Activity**: `MainActivity` host di Compose `NavHost`.
- **Navigation**: sealed class `Screen` con route typed.
- **DI**: Hilt + KSP. Binding interface→impl in `di/AppModule.kt`.
- **Coroutines**: scope da `viewModelScope` o `SupervisorJob` per repository long-lived.

## Riferimenti

- Core Rust: `core/src/lib.rs` (67 funzioni FFI esposte)
