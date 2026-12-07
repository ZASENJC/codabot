import org.gradle.api.artifacts.component.ModuleComponentIdentifier
import org.gradle.api.provider.ValueSource
import org.gradle.api.provider.ValueSourceParameters
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

abstract class RustlsVerifierVersion : ValueSource<String, RustlsVerifierVersion.Params> {
  interface Params : ValueSourceParameters {
    val lockFile: RegularFileProperty
  }

  override fun obtain(): String {
    val crateName = "rustls-platform-verifier-android"
    val version = parameters.lockFile.get().asFile.readLines().let { lines ->
      val nameIdx = lines.indexOfFirst { it.trim() == "name = \"$crateName\"" }
      if (nameIdx < 0) {
        null
      } else {
        lines.drop(nameIdx + 1)
          .firstOrNull { it.trimStart().startsWith("version = ") }
          ?.substringAfter('"', "")
          ?.substringBefore('"', "")
          ?.takeIf { it.isNotEmpty() }
      }
    }
    return version ?: throw GradleException("$crateName not found in Cargo.lock")
  }
}

val rustlsPlatformVerifierVersion = providers.of(RustlsVerifierVersion::class.java) {
  parameters.lockFile.set(layout.projectDirectory.file("../../../../../../Cargo.lock"))
}

configurations.configureEach {
  resolutionStrategy.eachDependency {
    if (requested.group == "org.rustls" && requested.name == "rustls-platform-verifier") {
      useVersion(rustlsPlatformVerifierVersion.get())
      because("native component version must match rustls-platform-verifier-android in Cargo.lock")
    }
  }
}

plugins {
  id("com.android.application")
  id("org.jetbrains.kotlin.android")
}

val stagingDirPath = providers.gradleProperty("tauriStagingDir").orNull
  ?: "../../../../../../build/mobile/tauri/staging"
val stagingDir = file(stagingDirPath)
val outBuildDir = providers.gradleProperty("tauriGradleBuildDir").orNull
  ?: "../../../../../../build/mobile/tauri/gradleApp"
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
  implementation("org.rustls:rustls-platform-verifier")
  implementation("androidx.appcompat:appcompat:1.7.0")
  implementation("androidx.core:core-ktx:1.15.0")
  implementation("androidx.activity:activity-ktx:1.9.3")
  implementation("androidx.lifecycle:lifecycle-process:2.8.7")
  implementation("androidx.webkit:webkit:1.12.1")
  implementation("com.google.android.material:material:1.12.0")
}

// 联网预取依赖，之后的构建用 --offline 完成。四个类路径只取外部模块：直接取 files 时，AGP 9 下的项目依赖
// （:tauri-android、:tauri-plugin-opener、:coda-mobile-plugin）同时提供多种产物变体，Gradle 会因无法选择而报变体歧义；
// 项目依赖本身就在仓库里，不需要下载，它们引入的外部依赖仍在解析结果里。
tasks.register("prepareDependencies") {
  doLast {
    androidComponents.sdkComponents.bootClasspath.get()
    for (name in listOf("debugCompileClasspath", "debugRuntimeClasspath", "releaseCompileClasspath", "releaseRuntimeClasspath")) {
      configurations.getByName(name).incoming.artifactView {
        componentFilter { it is ModuleComponentIdentifier }
      }.files.files
    }
    configurations.matching { it.isCanBeResolved && it.name.contains("kotlin", ignoreCase = true) }.forEach { it.files }
  }
}
