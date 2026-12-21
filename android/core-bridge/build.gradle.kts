plugins {
    alias(libs.plugins.android.library)
}

android {
    namespace = "app.droplink.corebridge"
    compileSdk = 34

    defaultConfig {
        minSdk = 26

        ndk {
            // Fase 3: ABI supportate dal core Rust
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(libs.kotlinx.coroutines.android)
}
