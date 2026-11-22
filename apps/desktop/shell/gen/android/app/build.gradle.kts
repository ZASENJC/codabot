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

fun signingProperty(name: String): String? =
  providers.environmentVariable(name).orNull?.takeIf { it.isNotEmpty() }
    ?: providers.gradleProperty(name).orNull?.takeIf { it.isNotEmpty() }

val defaultKeystoreFile = file("../../../../mobile/native/defaultSigning.keystore")
val isReleaseTaskRequested = gradle.startParameter.taskNames.any { it.contains("release", ignoreCase = true) }
val releaseKeystorePath = signingProperty("CODA_ANDROID_KEYSTORE_PATH")?.trim()
  ?: signingProperty("CODA_ANDROID_KEYSTORE")?.trim()
val releaseKeystorePassword = signingProperty("CODA_ANDROID_KEYSTORE_PASSWORD")
val releaseKeyAlias = signingProperty("CODA_ANDROID_KEY_ALIAS")?.trim()
val releaseKeyPassword = signingProperty("CODA_ANDROID_KEY_PASSWORD")

android {
  namespace = "com.coda.mobile"
  compileSdk {
    version = release(37) { minorApiLevel = 1 }
  }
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
    if (
      !releaseKeystorePath.isNullOrEmpty() &&
      !releaseKeystorePassword.isNullOrEmpty() &&
      !releaseKeyAlias.isNullOrEmpty() &&
      !releaseKeyPassword.isNullOrEmpty()
    ) {
      val resolvedStoreFile = file(releaseKeystorePath)
      if (!resolvedStoreFile.isFile) {
        throw GradleException("找不到 Android 发布签名文件：$resolvedStoreFile")
      }
      if (resolvedStoreFile.canonicalFile == defaultKeystoreFile.canonicalFile) {
        throw GradleException("Android 发布构建禁止使用仓库内的默认签名密钥 defaultSigning.keystore。")
      }
      create("releaseSigning") {
        storeFile = resolvedStoreFile
        storePassword = releaseKeystorePassword
        keyAlias = releaseKeyAlias
        keyPassword = releaseKeyPassword
      }
    } else if (isReleaseTaskRequested) {
      throw GradleException(
        "Android 发布构建缺少私有签名配置；请设置 CODA_ANDROID_KEYSTORE_PATH（或 CODA_ANDROID_KEYSTORE / CODA_ANDROID_KEYSTORE_BASE64）、CODA_ANDROID_KEYSTORE_PASSWORD、CODA_ANDROID_KEY_ALIAS 与 CODA_ANDROID_KEY_PASSWORD，禁止回退到默认签名。",
      )
    }
  }

  buildTypes {
    debug {
      signingConfig = signingConfigs.getByName("defaultSigning")
      isDebuggable = true
    }
    release {
      signingConfig = signingConfigs.findByName("releaseSigning")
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
