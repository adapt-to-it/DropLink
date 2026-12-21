import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.hilt)
    alias(libs.plugins.ksp)
    alias(libs.plugins.play.publisher)
}

// ──────────────────────────────────────────────────────────────────────────
// Release signing
//
// Le credenziali della upload key NON sono nel repo. Vengono lette in ordine:
//   1. Env vars: DROPLINK_KEYSTORE_PATH / _PASSWORD / _ALIAS / _KEY_PASSWORD
//   2. File `keystore.properties` nella root del modulo `android/` (gitignored)
//
// Se nessuna delle due fonti è disponibile, la `signingConfig` resta null e
// `assembleRelease`/`bundleRelease` falliranno: è il comportamento voluto —
// non vogliamo mai firmare release con la debug key per errore.
// ──────────────────────────────────────────────────────────────────────────
val keystoreProps = Properties().apply {
    val f = rootProject.file("keystore.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}

fun secret(envName: String, propName: String): String? =
    System.getenv(envName) ?: keystoreProps.getProperty(propName)

val ksPath = secret("DROPLINK_KEYSTORE_PATH", "storeFile")
val ksPwd = secret("DROPLINK_KEYSTORE_PASSWORD", "storePassword")
val ksAlias = secret("DROPLINK_KEY_ALIAS", "keyAlias")
val keyPwd = secret("DROPLINK_KEY_PASSWORD", "keyPassword")
val hasReleaseSigning = listOf(ksPath, ksPwd, ksAlias, keyPwd).all { !it.isNullOrBlank() }

android {
    namespace = "it.adaptit.droplink"
    // Compose 1.13 chiede di compilare contro l'API 37.1; targetSdk resta 36.
    compileSdk { version = release(37) { minorApiLevel = 1 } }

    defaultConfig {
        applicationId = "it.adaptit.droplink"
        minSdk = 26
        targetSdk = 36
        versionCode = 2
        // Nella release VERSION è il tag, per esempio v3.0.2.
        versionName = System.getenv("VERSION")?.removePrefix("v") ?: "3.0.1"

        vectorDrawables { useSupportLibrary = true }

        // Simboli di debug delle .so native (libdroplink_core.so) inclusi
        // nell'AAB. Play Console li estrae per simbolicare crash/ANR sul
        // codice Rust core. FULL = symbol table + DWARF debug info.
        ndk {
            debugSymbolLevel = "FULL"
        }
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = file(ksPath!!)
                storePassword = ksPwd
                keyAlias = ksAlias
                keyPassword = keyPwd
            }
        }
    }

    buildTypes {
        debug {
            isMinifyEnabled = false
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (hasReleaseSigning) signingConfig = signingConfigs.getByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources.excludes += "/META-INF/{AL2.0,LGPL2.1}"
    }
}

// La cartella `web/` (UI servita dal core Rust via HTTP) vive nella root del
// monorepo ed è condivisa con iOS/mac/Windows. La copiamo in
// `build/generated/web-assets/web/` per esporla come asset Android sotto
// `assets/web/...` — al primo avvio viene riversata in `filesDir/web-bundle/`
// per ottenere un path filesystem reale (gli asset compressi in APK non sono
// path filesystem accessibili dal core Rust).
val syncWebAssets = tasks.register<Sync>("syncWebAssets") {
    from(rootProject.layout.projectDirectory.dir("../web"))
    into(layout.buildDirectory.dir("generated/web-assets/web"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.assets?.addStaticSourceDirectory(
            layout.buildDirectory.dir("generated/web-assets").get().asFile.absolutePath,
        )
    }
}

tasks.matching {
    it.name.startsWith("merge") && it.name.endsWith("Assets") ||
    it.name.startsWith("package") && it.name.endsWith("Assets") ||
    it.name == "preBuild"
}.configureEach {
    dependsOn(syncWebAssets)
}

// ──────────────────────────────────────────────────────────────────────────
// Play Publisher — pubblicazione automatica su Internal Testing.
//
// Service Account JSON path letto da DROPLINK_PLAY_SA_JSON. Senza la env
// var i task `publish*` falliscono con messaggio chiaro: lo script
// `scripts/deploy-android-internal.sh` la setta prima di invocare gradle.
//
// `resolutionStrategy = "auto"` chiede al plugin di leggere l'ultimo
// versionCode dal track Play e fare +1 — niente file di stato locale,
// niente conflitti tra macchine diverse.
//
// `track = "internal"` → upload sempre su Internal Testing. Per altri track
// si invoca il task corrispondente (`publishProductionBundle`, ecc.).
// ──────────────────────────────────────────────────────────────────────────
// Il blocco `play { ... }` è attivo solo quando lo script di deploy lo
// richiede esplicitamente (DROPLINK_PLAY_DEPLOY=1). Per build locali e per il
// primo upload manuale (Play Console non ha ancora ricevuto un AAB → l'API
// `edits` ritorna errori) si lascia il plugin disabilitato e si usa
// `bundleRelease` puro che produce solo l'.aab firmato.
val playDeployEnabled = System.getenv("DROPLINK_PLAY_DEPLOY") == "1"
val playSaJson = System.getenv("DROPLINK_PLAY_SA_JSON")
if (playDeployEnabled && !playSaJson.isNullOrBlank()) {
    play {
        serviceAccountCredentials.set(file(playSaJson))
        track.set("internal")
        defaultToAppBundles.set(true)
        releaseStatus.set(com.github.triplet.gradle.androidpublisher.ReleaseStatus.DRAFT)
        resolutionStrategy.set(com.github.triplet.gradle.androidpublisher.ResolutionStrategy.AUTO)
    }
}

dependencies {
    implementation(project(":core-bridge"))

    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.activity.compose)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.ui)
    implementation(libs.androidx.ui.graphics)
    implementation(libs.androidx.ui.tooling.preview)
    implementation(libs.androidx.material3)
    implementation(libs.androidx.material.icons.extended)
    implementation(libs.androidx.navigation.compose)
    debugImplementation(libs.androidx.ui.tooling)

    implementation(libs.hilt.android)
    implementation(libs.hilt.navigation.compose)
    ksp(libs.hilt.compiler)
    // Dagger 2.61 legge i metadata Kotlin fino alla 2.4: serve la versione allineata a Kotlin.
    ksp(libs.kotlin.metadata.jvm)

    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.qrose)
    implementation(libs.androidx.core.splashscreen)
}
