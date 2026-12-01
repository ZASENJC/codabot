# Android 安装包第三方说明

## jsQR 1.4.0

扫码使用 [jsQR](https://github.com/cozmo/jsQR) 读取摄像头帧或图片中的二维码，未修改上游库。许可证为 Apache-2.0，原文随 APK 保存在 `assets/jsqrLicense.txt`。

## 原生与平台依赖

Android 客户端采用单进程 Rust 原生宿主（`libcoda_desktop_lib.so`）与 Tauri 2 Android 外壳，不再携带 Bun 运行时或 `libbun.so`。Rust 侧依赖版本与许可证由根 `Cargo.lock` 锁定管理；Android Java/Kotlin 侧依赖（含 `org.rustls:rustls-platform-verifier` 与 AndroidX 组件）由 Gradle 配置并受仓库构建脚本锁定版本解析。
