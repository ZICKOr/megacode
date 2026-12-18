plugins {
    id("com.android.application")
}

// Read version from Cargo.toml
val appVersion = try {
    val cargoContent = File(rootDir.parentFile, "Cargo.toml").readText()
    val versionMatch = Regex("^version = \"([^\"]+)\"", RegexOption.MULTILINE).find(cargoContent)
    versionMatch?.groupValues?.get(1) ?: "0.0.0"
} catch (e: Exception) { "0.0.0" }

val versionParts = appVersion.split(".")
val major = versionParts.getOrNull(0)?.toIntOrNull() ?: 0
val minor = versionParts.getOrNull(1)?.toIntOrNull() ?: 0
val patch = versionParts.getOrNull(2)?.toIntOrNull() ?: 0
val versionCode = major * 10000 + minor * 100 + patch

android {
    namespace = "com.megacode.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.megacode.app"
        minSdk = 26
        targetSdk = 35
        versionCode = versionCode
        versionName = appVersion
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // No signing config - build uses debug keystore
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("com.google.zxing:core:3.5.2")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    implementation("androidx.camera:camera-core:1.3.4")
    implementation("androidx.camera:camera-camera2:1.3.4")
}