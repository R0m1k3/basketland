import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

// Signature : variables d'environnement (CI) ou `android/keystore.properties` (local, jamais
// versionné). Sans elles, l'APK release n'est pas signé (seul le debug l'est, clé de debug).
val keystoreProps = Properties().apply {
    val f = rootProject.file("keystore.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}
fun signingValue(env: String, prop: String): String? =
    System.getenv(env)?.takeIf { it.isNotBlank() } ?: keystoreProps.getProperty(prop)

val storePath = signingValue("ANDROID_KEYSTORE_PATH", "storeFile")

// Version : `BL_VERSION_NAME` / `BL_VERSION_CODE` (CI, tag `android-vX.Y.Z`), sinon valeurs de dev.
val blVersionName = System.getenv("BL_VERSION_NAME")?.takeIf { it.isNotBlank() } ?: "0.4.0-dev"
val blVersionCode = System.getenv("BL_VERSION_CODE")?.toIntOrNull() ?: 1

android {
    namespace = "app.basketland"
    compileSdk = 35

    defaultConfig {
        applicationId = "app.basketland"
        // Fire OS 7 (Fire TV Cube 2e gén.) = Android 9.
        minSdk = 28
        targetSdk = 35
        versionCode = blVersionCode
        versionName = blVersionName
        // FFmpeg : seulement les processeurs des TV.
        ndk { abiFilters += listOf("armeabi-v7a", "arm64-v8a") }
        buildConfigField("String", "SITE_URL", "\"https://land.vonrodbox.eu\"")
        buildConfigField("String", "RELEASES_API", "\"https://api.github.com/repos/R0m1k3/basketland/releases?per_page=30\"")
    }

    signingConfigs {
        if (storePath != null) {
            create("release") {
                storeFile = file(storePath)
                storePassword = signingValue("ANDROID_KEYSTORE_PASSWORD", "storePassword")
                keyAlias = signingValue("ANDROID_KEY_ALIAS", "keyAlias")
                // Magasin PKCS12 : même mot de passe pour la clé, sauf indication contraire.
                keyPassword = signingValue("ANDROID_KEY_PASSWORD", "keyPassword")
                    ?: signingValue("ANDROID_KEYSTORE_PASSWORD", "storePassword")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (storePath != null) signingConfig = signingConfigs.getByName("release")
        }
    }

    buildFeatures {
        buildConfig = true
        compose = true
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
        unitTests.isIncludeAndroidResources = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }

    lint {
        abortOnError = true
        // Appli installée à la main (pas de Play Store) : l'avertissement sur la version cible ne s'applique pas.
        disable += listOf("OldTargetApi", "IconMissingDensityFolder", "DataExtractionRules", "ObsoleteSdkInt")
    }
}

dependencies {
    // Versions compatibles compileSdk 35 / AGP 8.7.3 / Kotlin 2.0.21.
    val media3 = "1.8.0"
    implementation("androidx.media3:media3-exoplayer:$media3")
    implementation("androidx.media3:media3-exoplayer-hls:$media3")
    implementation("androidx.media3:media3-ui:$media3")
    implementation("androidx.media3:media3-datasource-okhttp:$media3")
    implementation("androidx.media3:media3-session:$media3")
    // Décodeur audio FFmpeg dans l'appli (GPL 3, projet Jellyfin) ; même version que Media3.
    implementation("org.jellyfin.media3:media3-ffmpeg-decoder:$media3+1")

    implementation(platform("androidx.compose:compose-bom:2025.05.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.tv:tv-material:1.0.1")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.navigation:navigation-compose:2.8.9")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")

    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("io.coil-kt:coil-compose:2.7.0")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.7.3")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
    testImplementation("com.squareup.okhttp3:mockwebserver:4.12.0")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
    // Écrans Compose et ExoPlayer testés sans appareil (Android simulé sur la JVM).
    testImplementation("org.robolectric:robolectric:4.14.1")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
    testImplementation("androidx.media3:media3-test-utils:$media3")
}
