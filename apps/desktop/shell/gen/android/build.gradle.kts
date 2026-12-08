import org.gradle.api.artifacts.component.ModuleComponentIdentifier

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

// tauri 与 tauri-plugin-opener 自带的 Android 库写死 compileSdk 36；在其构建脚本执行完后统一改按 37.1 编译，
// 构建机只需安装与 app、插件相同的 SDK Platform 37.1（build.ts 也只检查这一版）。compileSdk 只决定编译时可见的 API，不改变运行行为。
subprojects {
  if (name == "tauri-android" || name == "tauri-plugin-opener") {
    plugins.withId("com.android.library") {
      extensions.configure<com.android.build.api.variant.LibraryAndroidComponentsExtension> {
        finalizeDsl { android ->
          android.compileSdk {
            version = release(37) { minorApiLevel = 1 }
          }
        }
      }
    }
  }
}

// 联网预取各 Android 库子项目自己的依赖：库按自身声明的版本单独编译（例如 tauri-android 要 core-ktx 1.7.0），
// 不跟 app 的解析结果走，只预取 app 的类路径时离线构建会缺包。app 的同名任务在 app/build.gradle.kts，
// prepare.ts 用不带项目前缀的任务名一次跑全部；同样只取外部模块，避开项目依赖的变体歧义。
subprojects {
  if (name != "app") {
    tasks.register("prepareDependencies") {
      doLast {
        for (configName in listOf("debugCompileClasspath", "debugRuntimeClasspath", "releaseCompileClasspath", "releaseRuntimeClasspath")) {
          configurations.findByName(configName)?.incoming?.artifactView {
            componentFilter { it is ModuleComponentIdentifier }
          }?.files?.files
        }
        configurations.matching { it.isCanBeResolved && it.name.contains("kotlin", ignoreCase = true) }.forEach { it.files }
      }
    }
  }
}
