import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.zenden.receiver"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.zenden.receiver"
        minSdk = 30
        targetSdk = 36
        versionCode = 11
        versionName = "0.1.0"
    }

    // The receiver engine is shared with the Tauri app in mobile/.
    sourceSets["main"].java.srcDir("../../mobile/engine")

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}
