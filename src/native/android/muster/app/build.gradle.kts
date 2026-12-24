import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Release signing (ADR 0021). The keystore and its passwords stay on the
// release Mac, outside the repository, in a properties file (storeFile,
// storePassword, keyAlias, keyPassword) named by MUSTER_ANDROID_SIGNING; a
// relative storeFile is found beside that file. Without it the release APK
// is unsigned, and the GitHub publisher refuses it.
class ReleaseKey(val storeFile: File, val storePassword: String, val keyAlias: String, val keyPassword: String)

val releaseSigning = providers.environmentVariable("MUSTER_ANDROID_SIGNING").orNull?.let { path ->
    val source = File(path).absoluteFile
    if (!source.isFile) throw GradleException("MUSTER_ANDROID_SIGNING: $source is not a file")
    val values = Properties().apply { source.inputStream().use { load(it) } }
    fun required(key: String): String = values.getProperty(key)?.takeIf { it.isNotBlank() }
        ?: throw GradleException("MUSTER_ANDROID_SIGNING: $source does not set $key")
    val store = source.parentFile.resolve(required("storeFile"))
    if (!store.isFile) throw GradleException("MUSTER_ANDROID_SIGNING: keystore $store is not a file")
    ReleaseKey(store, required("storePassword"), required("keyAlias"), required("keyPassword"))
}

android {
    namespace = "dev.linsheng.muster.app"
    compileSdk = 35
    // The NDK that :core builds with. The app strips the native libraries it
    // packages with its own NDK; without this it asks for AGP's default
    // version, and where that is not installed it packages them unstripped
    // (a 428 MB APK instead of under 100 MB).
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "dev.linsheng.muster"
        minSdk = 28
        targetSdk = 35
        versionCode = 12
        versionName = "26.12.24"
        // Only arm64-v8a is shipped; this also drops the other ABIs that
        // dependencies bring (ADR 0020).
        ndk { abiFilters += "arm64-v8a" }
    }

    signingConfigs {
        if (releaseSigning != null) {
            create("release") {
                storeFile = releaseSigning.storeFile
                storePassword = releaseSigning.storePassword
                keyAlias = releaseSigning.keyAlias
                keyPassword = releaseSigning.keyPassword
            }
        }
    }

    buildTypes {
        release {
            if (releaseSigning != null) signingConfig = signingConfigs.getByName("release")
        }
    }

    buildFeatures { compose = true }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }

    packaging { resources.excludes += "/META-INF/{AL2.0,LGPL2.1}" }
}

dependencies {
    implementation(project(":core"))

    // Its androidx.graphics:graphics-path 1.0.1 is already 16 KB aligned
    // (ADR 0020). BOMs with graphics-path 1.1.0 (2026.11.01 and later) need
    // AGP 9.1 and compileSdk 37.
    val composeBom = platform("androidx.compose:compose-bom:2024.12.01")
    implementation(composeBom)
    implementation("androidx.activity:activity-compose:1.10.0")
    implementation("androidx.biometric:biometric:1.2.0-alpha05")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-process:2.8.7")
    // A foldable's hinge for the half-fold workspace (display/FoldDisplay.kt).
    implementation("androidx.window:window:1.3.0")
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    implementation("com.google.zxing:core:3.5.3")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    debugImplementation("androidx.compose.ui:ui-tooling")
    // The pinyin engine, keyboard layout and workspace geometry run on the host.
    testImplementation("junit:junit:4.13.2")
}
