buildscript {
  dependencies {
    classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.4.20")
  }
}

plugins {
  id("com.android.application") version "9.4.0"
}

layout.buildDirectory.set(file("../../../../build/mobile/native"))

fun signingProperty(name: String): String? =
  providers.environmentVariable(name).orNull?.takeIf { it.isNotEmpty() }
    ?: providers.gradleProperty(name).orNull?.takeIf { it.isNotEmpty() }

val isReleaseTaskRequested = gradle.startParameter.taskNames.any { it.contains("release", ignoreCase = true) }
val defaultKeystoreFile = file("defaultSigning.keystore")
val releaseKeystorePath = signingProperty("CODA_ANDROID_KEYSTORE")?.trim()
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
    if (!releaseKeystorePath.isNullOrEmpty() && !releaseKeystorePassword.isNullOrEmpty() && !releaseKeyAlias.isNullOrEmpty() && !releaseKeyPassword.isNullOrEmpty()) {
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
        "Android 发布构建缺少私有签名配置；请设置 CODA_ANDROID_KEYSTORE（或 CODA_ANDROID_KEYSTORE_BASE64）、CODA_ANDROID_KEYSTORE_PASSWORD、CODA_ANDROID_KEY_ALIAS 与 CODA_ANDROID_KEY_PASSWORD，禁止回退到默认签名。"
      )
    }
  }
  buildTypes {
    debug { signingConfig = signingConfigs.getByName("defaultSigning") }
    release {
      signingConfig = signingConfigs.findByName("releaseSigning")
      isMinifyEnabled = true
      isShrinkResources = true
      proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
    }
  }
  sourceSets {
    getByName("main") {
      manifest.srcFile("../../../../build/mobile/staging/manifest.xml")
      java.directories.apply { clear(); add(file("src").path) }
      kotlin.directories.apply { clear(); add(file("src").path) }
      res.directories.apply { clear(); add("../../../../build/mobile/staging/res") }
      assets.directories.apply { clear(); add("../../../../build/mobile/staging/assets") }
      jniLibs.directories.apply { clear(); add("../../../../build/mobile/staging/lib") }
    }
  }
  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
  }
  lint { checkReleaseBuilds = false }
  packaging {
    jniLibs {
      useLegacyPackaging = true
      // ACT: 官方 Gecko 与 Bun 二进制已处理符号，保留原文件，避免安装 NDK 重新剥离。
      keepDebugSymbols += "**/*.so"
    }
  }
}

dependencies {
  implementation("org.mozilla.geckoview:geckoview-arm64-v8a:157.0.20261005135250")
}

tasks.withType<JavaCompile>().configureEach { options.encoding = "UTF-8" }

tasks.register("prepareDependencies") {
  doLast {
    androidComponents.sdkComponents.bootClasspath.get()
    configurations.getByName("debugCompileClasspath").files
    configurations.getByName("debugRuntimeClasspath").files
    configurations.getByName("releaseCompileClasspath").files
    configurations.getByName("releaseRuntimeClasspath").files
    configurations.matching { it.isCanBeResolved && it.name.contains("kotlin", ignoreCase = true) }.forEach { it.files }
  }
}
