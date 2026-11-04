# 本地音频 WASM 核心

本包迁移自 tone-music 的 `audio-tools`，来源文件 SHA-256 和来源提交见 `sourceManifest.json`。保留 `AudioProject` 等 wasm-bindgen 导出以及 `mp3`、`flac`、`opus`、`vorbis`、`aac` feature；默认启用全部编码器。源项目 MIT 许可及 vendor 许可证和补丁说明位于 `vendor/`。

构建要求 Rust 工具链、`wasm32-unknown-unknown` target、`wasm-bindgen-cli 0.2.105` 和 Bun，项目依赖按工作区常规方式安装。运行 `bun run build` 生成 `dist/coda_audio_tools.js`、`dist/coda_audio_tools_bg.wasm` 和类型声明，使用 `--locked` 固定依赖。构建前清理旧输出，失败时移除输出目录。

WASM 提供音频核心，不包含 Worker 桥接或界面；它们由其他任务实现。Vorbis 单声道配置说明见 `vendor/toneMusic/assetNotice.md`。
