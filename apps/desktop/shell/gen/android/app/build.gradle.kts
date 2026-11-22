import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
  id("com.android.application")
  id("org.jetbrains.kotlin.android")
}

val stagingDirPath = providers.gradleProperty("tauriStagingDir").orNull
  ?: "../../../../../build/mobile/tauri/staging"
val stagingDir = file(stagingDirPath)
val outBuildDir = providers.gradleProperty("tauriGradleBuildDir").orNull
  ?: "../../../../../build/mobile/tauri/gradleApp"
layout.buildDirectory.set(file(outBuildDir))

val defaultKeystoreFile = file("../../../../mobile/native/defaultSigning.keystore")
val isReleaseTaskRequested = gradle.startParameter.taskNames.any { it.contains("release", ignoreCase = true) }

android {
  namespace = "com.coda.mobile"
  compileSdk = 36
  buildToolsVersion = "36.0.0"

  defaultConfig {
    applicationId = "com.coda.mobile"
    minSdk = 26
    targetSdk = 34
    versionCode = providers.gradleProperty("mobileVersionCode").orElse("1").get().toInt()
    versionName = providers.gradleProperty("mobileVersion").orElse("0.1.0").get()
    ndk { abiFilters += "arm64-v8a" }
  }

  signingConfigs {
    create("defaultSigning") {
      storeFile = defaultKeystoreFile
      storePassword = "android"
      keyAlias = "androiddebugkey"
      keyPassword = "android"
    }
  }

  buildTypes {
    debug {
      signingConfig = signingConfigs.getByName("defaultSigning")
      isDebuggable = true
    }
    release {
      if (isReleaseTaskRequested) {
        throw GradleException("Tauri Android release 簽章與發布鏈核驗將於 H3 階段啟用，H1 僅允許 debug 建置。")
      }
      isMinifyEnabled = true
      isShrinkResources = true
      proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
    }
  }

  sourceSets {
    getByName("main") {
      kotlin.directories.add(file("$stagingDir/kotlinGen").path)
      res.directories.add(file("$stagingDir/res").path)
      assets.directories.add(file("$stagingDir/assets").path)
      jniLibs.directories.add(file("$stagingDir/jniLibs").path)
    }
  }

  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
  }

  buildFeatures {
    buildConfig = true
  }

  lint {
    checkReleaseBuilds = false
  }

  packaging {
    jniLibs {
      useLegacyPackaging = true
      keepDebugSymbols += "**/*.so"
    }
  }
}

kotlin {
  compilerOptions {
    jvmTarget = JvmTarget.JVM_17
  }
}

dependencies {
  implementation(project(":tauri-android"))
  implementation(project(":tauri-plugin-opener"))
  implementation(project(":coda-mobile-plugin"))
  implementation("androidx.appcompat:appcompat:1.7.0")
  implementation("androidx.core:core-ktx:1.15.0")
  implementation("androidx.activity:activity-ktx:1.9.3")
  implementation("androidx.lifecycle:lifecycle-process:2.8.7")
  implementation("androidx.webkit:webkit:1.12.1")
  implementation("com.google.android.material:material:1.12.0")
}
