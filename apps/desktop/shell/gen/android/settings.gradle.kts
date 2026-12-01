pluginManagement {
  repositories {
    google()
    mavenCentral()
    gradlePluginPortal()
  }
}

dependencyResolutionManagement {
  repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
  repositories {
    google()
    mavenCentral()
    maven {
      url = uri("https://github.com/rustls/rustls-platform-verifier/raw/maven-archive/android-release-support/maven/")
    }
  }
}

rootProject.name = "codaMobileTauri"

include(":app")
include(":coda-mobile-plugin")
project(":coda-mobile-plugin").projectDir = file("../../../mobile/tauriPlugin")

val tauriAndroidDir = providers.gradleProperty("tauriAndroidDir").orNull
  ?: throw GradleException("缺少 -PtauriAndroidDir（tauri-2.x/mobile/android 路徑）")
include(":tauri-android")
project(":tauri-android").projectDir = file(tauriAndroidDir)

val tauriOpenerAndroidDir = providers.gradleProperty("tauriOpenerAndroidDir").orNull
  ?: throw GradleException("缺少 -PtauriOpenerAndroidDir（tauri-plugin-opener-2.x/android 路徑）")
include(":tauri-plugin-opener")
project(":tauri-plugin-opener").projectDir = file(tauriOpenerAndroidDir)
