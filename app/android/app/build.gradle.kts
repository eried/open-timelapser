plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "org.opentimelapser.opentimelapser"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        // TODO: Specify your own unique Application ID (https://developer.android.com/studio/build/application-id.html).
        applicationId = "org.opentimelapser.opentimelapser"
        // You can update the following values to match your application needs.
        // For more information, see: https://flutter.dev/to/review-gradle-config.
        // Android 11: folders and cards can be read directly.
        minSdk = 30
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
        // The photo engine is built for these phones only, by tool/build_android.sh.
        ndk { abiFilters += "arm64-v8a" }
    }

    // The AI in-betweener is started as a program, so it must lie on the phone as a file.
    packaging { jniLibs { useLegacyPackaging = true } }

    // Releases are signed with the app's own key, made by tool/make_android_key.ps1. Builds
    // without it get the key every developer has, and can't update a released app.
    val key = System.getenv("OTL_KEY")
    signingConfigs {
        if (key != null) create("own") {
            storeFile = file(key)
            storePassword = System.getenv("OTL_KEY_PASSWORD")
            keyAlias = "timelapser"
            keyPassword = System.getenv("OTL_KEY_PASSWORD")
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.getByName(if (key != null) "own" else "debug")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
