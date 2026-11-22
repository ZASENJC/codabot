plugins {
  id("com.android.application") version "9.4.0" apply false
  id("com.android.library") version "9.4.0" apply false
  id("org.jetbrains.kotlin.android") version "2.4.20" apply false
}

val gradleBuildRoot = providers.gradleProperty("tauriGradleRootDir").orNull
  ?: "../../../../../build/mobile/tauri/gradleBuild"
layout.buildDirectory.set(file("$gradleBuildRoot/root"))

subprojects {
  if (name != "app") {
    layout.buildDirectory.set(file("$gradleBuildRoot/subprojects/$name"))
  }
}
