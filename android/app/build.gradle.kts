import java.io.File
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("dev.flutter.flutter-gradle-plugin")
}

val googleServicesFile = File("${project.projectDir}/google-services.json")
if (googleServicesFile.exists()) {
    apply(plugin = "com.google.gms.google-services")
} else {
    println("google-services.json not found, skipping Firebase plugin")
}

android {
    namespace = "com.ghost.ghost_sovereign"
    compileSdk = 37
    ndkVersion = "28.2.13676358"

    compileOptions {
        isCoreLibraryDesugaringEnabled = true
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = true
    }

    kotlin {
        compilerOptions {
            jvmTarget.set(JvmTarget.JVM_17)
        }
    }

    defaultConfig {
        applicationId = "com.ghost.ghost_sovereign"
        minSdk = 24
        targetSdk = 37
        // Keep Android package versions sourced from pubspec.yaml.
        // Flutter adds ABI-specific offsets to split APK version codes.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
        // Play Integrity cloud project number — injected via env GHOST_CLOUD_PROJECT_NUMBER, defaults to 0 (dev stub)
        val cpn = System.getenv("GHOST_CLOUD_PROJECT_NUMBER")?.toLongOrNull() ?: 0L
        buildConfigField("long", "GHOST_CLOUD_PROJECT_NUMBER", "${cpn}L")
        val integrityEnabled = System.getenv("GHOST_PLAY_INTEGRITY_ENABLED")?.toBooleanStrictOrNull() ?: false
        // The Android client currently has no trusted backend verifier contract.
        // Never ship a build that enables token enforcement without server-side
        // decoding, verdict validation, replay protection, and policy decisions.
        if (integrityEnabled) {
            throw GradleException(
                "GHOST_PLAY_INTEGRITY_ENABLED cannot be true: server-side Play Integrity verification is not implemented."
            )
        }
        buildConfigField("boolean", "GHOST_PLAY_INTEGRITY_ENABLED", integrityEnabled.toString())
    }

    // CI: if KEYSTORE_B64 is set, CI workflow should decode via:
    //   echo "$KEYSTORE_B64" | base64 -d > /tmp/keystore.jks && export KEYSTORE_PATH=/tmp/keystore.jks
    // before invoking flutter build.
    signingConfigs {
        create("release") {
            storeFile = System.getenv("KEYSTORE_PATH")
                ?.takeIf { it.isNotBlank() }
                ?.let { file(it) }
            storePassword = System.getenv("KEYSTORE_PASSWORD")
            keyAlias = System.getenv("KEY_ALIAS")
            keyPassword = System.getenv("KEY_PASSWORD")
        }
    }

    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "armeabi-v7a", "x86_64")
            isUniversalApk = false
        }
    }

    // Bundle builds (flutter build appbundle) must not have splits abi
    // enabled alongside ndk abiFilters (AGP mutual exclusivity).
    // Flutter's split-per-abi property is true only for `apk --split-per-abi`.
    // Disable splits for AAB to allow Flutter's abiFilters path to configure cleanly.
    if (project.findProperty("split-per-abi")?.toString()?.toBoolean() != true) {
        android.splits.abi.isEnable = false
    }

    buildTypes {
        getByName("release") {
            val releaseSigning = signingConfigs.getByName("release")
            // FINAL HARDENING: release builds require a release keystore — NO debug fallback.
            // Enforced at CONFIGURATION time only when a release task is actually
            // requested (assembleRelease/bundleRelease) or GHOST_REQUIRE_SIGNING=1,
            // so debug/verification builds (PRs, forks, `flutter build apk --debug`)
            // still configure. Debug builds never consume this signingConfig.
            // Spec 3: If KEYSTORE_PATH/KEYSTORE_PASSWORD/KEY_ALIAS/KEY_PASSWORD missing
            // for a release build, fail immediately — never silently use debug key.
            val requestedTasks =
                project.gradle.startParameter.taskNames.joinToString(" ")
            val enforceSigning =
                requestedTasks.contains("release", ignoreCase = true) ||
                System.getenv("GHOST_REQUIRE_SIGNING") == "1"
            if (enforceSigning) {
                if (releaseSigning.storeFile == null) {
                    throw GradleException(
                        "SECURITY: Release signingConfig.storeFile is null. " +
                        "Set KEYSTORE_PATH/KEYSTORE_PASSWORD/KEY_ALIAS/KEY_PASSWORD env vars. " +
                        "Refusing to sign release with debug key — no fallback allowed. " +
                        "For CI, inject via KEYSTORE_B64 secret; for local, export KEYSTORE_PATH."
                    )
                }
                // Validate remaining fields even when storeFile present
                if (releaseSigning.storePassword == null || releaseSigning.keyAlias == null || releaseSigning.keyPassword == null) {
                    throw GradleException(
                        "Release signingConfig incomplete: KEYSTORE_PASSWORD/KEY_ALIAS/KEY_PASSWORD must be set when KEYSTORE_PATH is set."
                    )
                }
            } else {
                logger.warn(
                    "Ghost: configuring without release keystore " +
                    "(tasks: $requestedTasks). Release tasks will fail unless signing is provided."
                )
            }
            signingConfig = releaseSigning
            isMinifyEnabled = true
            isShrinkResources = true
            isDebuggable = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }
}

dependencies {
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs:2.1.4")
    implementation("com.google.android.play:integrity:1.4.0")
    // Match flutter_webrtc 1.6.2+hotfix.3's maintained libwebrtc artifact.
    // Keep this direct dependency because app Kotlin screen-capture code imports org.webrtc APIs.
    implementation("io.github.webrtc-sdk:android:150.7871.01")
    testImplementation("junit:junit:4.13.2")
}

flutter {
    source = "../.."
}
