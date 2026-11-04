# tone-music 本地音频工具 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将 tone-music 的剪辑、七格式转换、变速变调、频谱和 OPFS 资源管理完整接入现有音频节点。

**Architecture:** `packages/musicAudio` 保留纯 Rust/WASM 核心并提供 TypeScript Worker 桥；跨节点 Vue 工具界面放在 `packages/nodeShared`，宿主节点负责工程文件和结果节点创建。

**Tech Stack:** Rust、wasm-bindgen、Web Worker、OPFS、TypeScript、Vue、Vite、Bun。

**Spec:** `docs/archive/superpowers/specs/toneMusicIntegrationDesign.md`

## Global Constraints

- 本地处理不调用账号、上传或生成接口，不做远程回退；不使用 C/FFI。
- 不新增测试模块、测试依赖或自检入口；复用源项目已有验证命令；不新增 Git commit。
- 保留 vendor 与许可证；新文件小驼峰；构建产物不能代替源码。
- 现有 FFmpeg 功能在新链路验证前保持可用，切换后只留一个公共入口。

## Review Focus

- 双工具同时运行：Worker/OPFS/锁必须隔离，不互删缓存（Task 2 的浏览器验证）。
- OPFS 不可用或重载遗留：明确提示并清理，不能静默突破大小限制（Task 2）。
- MP3/M4A 采样延迟与尾部：必须保留有效采样范围（Task 1 的已有 WASM/FFmpeg 验证）。
- 取消/离开/换账号：终止 Worker、撤销 Blob、清理目录（Task 3）。
- 桌面包：必须实际包含 WASM/Worker，而非仅开发模式可用（Task 4）。

---

### Task 1: 迁移纯 Rust 音频核心与构建

**Files:**
- Create: `packages/musicAudio/Cargo.toml`, `packages/musicAudio/Cargo.lock`, `packages/musicAudio/src/**/*`
- Create: `packages/musicAudio/vendor/**/*`, `packages/musicAudio/package.json`, `packages/musicAudio/tsconfig.json`
- Create: `packages/musicAudio/scripts/build.ts`, `packages/musicAudio/README.md`, `packages/musicAudio/sourceManifest.json`

**Interfaces:**
- Produces: 与源 `audio-tools/src/lib.rs` 等价的 WASM 导出入口，以及可重复构建的 `dist/`。
- 不改变编解码 feature 名称：`mp3`、`flac`、`opus`、`vorbis`、`aac`。

- [ ] **Step 1: 复制实际核心与许可**
  - 从源快照复制 `audio-tools/src`、vendor、锁定清单和 NOTICE；记录来源哈希，不复制 target、测试目录、`#[cfg(test)]` 模块或测试产物。
  - 保持 Symphonia/rubato/编码器版本与源一致，不新增 C/FFI。

- [ ] **Step 2: 接入可重复构建**
  - 构建脚本调用已有 wasm32/wasm-bindgen 工具链，输出 ESM WASM/JS 到包内 `dist/`，失败必须中止，不能沿用旧产物伪报成功。
  - 文档记录 `wasm32-unknown-unknown` 与 `wasm-bindgen-cli 0.2.105` 要求。

- [ ] **Step 3: 验证核心**
  - 在源项目运行其已有 Rust 测试，不把测试代码复制进目标仓库。
  - 运行目标包构建和源项目已有 WASM/FFmpeg 检查，覆盖七格式、72 条 MP3/M4A 路径、非整千采样率和长音频。

### Task 2: TypeScript Worker 与 OPFS 资源管理

**Files:**
- Create: `packages/musicAudio/src/worker/index.ts`, `packages/musicAudio/src/worker/protocol.ts`, `packages/musicAudio/src/worker/cache.ts`
- Create: `packages/musicAudio/src/client.ts`, `packages/musicAudio/src/types.ts`, `packages/musicAudio/src/index.ts`

**Interfaces:**
- Produces: `createMusicAudioClient()`。
```ts
export type MusicAudioProgress = { stage: "read" | "decode" | "resample" | "edit" | "encode" | "transform" | "spectrum"; done?: number; total?: number };
export type MusicAudioOutput = { format: "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "opus"; sampleRate?: number; channels?: 1 | 2; bitrateKbps?: number };
export type MusicAudioEditOperation = { kind: "trim"; start: number; end: number } | { kind: "gain"; gain: number } | { kind: "normalize" } | { kind: "fadeIn" | "fadeOut"; curve: "linear" | "logarithmic" | "sCurve"; start: number; end: number };
export type MusicAudioRequest =
  | { action: "edit"; sources: { id: string; file: File }[]; operations: MusicAudioEditOperation[]; output: MusicAudioOutput }
  | { action: "convert"; sources: { id: string; file: File }[]; output: MusicAudioOutput }
  | { action: "transform"; source: File; speed: number; semitones: number; output: MusicAudioOutput }
  | { action: "spectrum"; source: File; windowSize: 512 | 1024 | 2048 | 4096; scale: "linear" | "logarithmic" };
export type MusicAudioResult = { kind: "audio"; files: { name: string; bytes: Uint8Array; mimeType: string }[] } | { kind: "spectrum"; windows: { time: number; frequencies: Float32Array; magnitudes: Float32Array }[] };
export interface MusicAudioClient { run(request: MusicAudioRequest, onProgress?: (progress: MusicAudioProgress) => void, signal?: AbortSignal): Promise<MusicAudioResult>; dispose(): Promise<void> }
```
  - `File` 只在浏览器边界出现；Worker 内使用传输后的句柄和分块，不传工程绝对路径。

- [ ] **Step 1: 实现每实例 Worker 协议**
  - 每个客户端独立 Worker、请求 ID、取消、进度、错误和 dispose；迟到响应不得写入新任务。
  - FileReaderSync 1 MiB、PCM 16384 f32/块、最近 8 块缓存及当前窗口。

- [ ] **Step 2: OPFS 与限制**
  - Web Lock、目录实例隔离、未修改块共享、重载遗留清理；OPFS 不可用时明确提示内存模式。
  - 128 MiB/20 分钟/256 MiB PCM/16 文件/128 MiB 结果上限全部在核心执行。

- [ ] **Step 3: 验证**
  - 运行 typecheck/build；在真实浏览器同时运行两个工具、取消、重载和清理，验证实际进度和资源释放。

### Task 3: 四类 Vue 工具界面

**Files:**
- Create: `packages/nodeShared/src/components/musicAudioWorkbench.vue`, `packages/nodeShared/src/components/musicAudioEditor.vue`, `packages/nodeShared/src/components/musicAudioConverter.vue`, `packages/nodeShared/src/components/musicAudioTransform.vue`, `packages/nodeShared/src/components/musicAudioSpectrum.vue`
- Modify: `packages/nodeShared/src/components/index.ts` 或实际公开出口
- Modify: `packages/nodeShared/package.json`

**Interfaces:**
- Consumes: `createMusicAudioClient()` 与宿主文件/下载适配。
- Produces: 可复用 `<musicAudioWorkbench />` 及四个独立工具视图。

- [ ] **Step 1: 剪辑**
  - 波形/选区/缩放/试听/裁剪/剪切/分割导出/三类淡化/包络/增益/标准化/拼接/撤销重做；100 步与 16 素材限制。

- [ ] **Step 2: 转换、变速变调与频谱**
  - 七格式和实际编码选项、CBR/VBR、队列与 ZIP；0.5–2x、±12 半音；FFT 四窗口、线性/对数和概览。
  - 不显示未编译能力，所有限制与错误可见。

- [ ] **Step 3: 可访问性与验证**
  - 键盘、焦点、深色/浅色、窄屏、减少动态效果；实际浏览器逐工具操作并验证输出。

### Task 4: 音频节点接入与桌面交付

**Files:**
- Modify: `packages/nodes/audioNode/src/components/audioActions.vue`, `packages/nodes/audioNode/src/index.vue`, `packages/nodes/audioNode/package.json`, `packages/nodes/audioNode/readme.md`
- Modify: `packages/nodes/audioGenerationNode/src/index.vue`, `packages/nodes/audioGenerationNode/package.json`
- Modify: `package.json`, `bun.lock`, `docs/development.md`, `docs/moduleBoundaries.md`

**Interfaces:**
- Consumes: 共享 workbench 与宿主 `useWorkspaceFiles`/历史/节点创建能力。
- Produces: 从素材或生成结果进入工具，输出普通音频节点。

- [ ] **Step 1: 统一处理入口**
  - 原截取/变速先保留，新四工具验证后在公共 `audioActions` 一次切换，不长期并存两套按钮。
  - 输出写入新工程素材路径，不覆盖原文件；撤销/复制节点引用保持有效。

- [ ] **Step 2: 构建与桌面包**
  - 在根构建中显式包含 musicAudio 构建及节点依赖；失败不能继续复用陈旧 WASM。
  - 更新 lockfile 仅由包管理器生成，更新相关文档和 AGENTS.md 中变化的行为。

- [ ] **Step 3: 最终验证**
  - 执行 `bun run typecheck`、`bun run build`、`bun run build:desktop`。
  - 在本地测试桌面版本实际打开四工具，确认 WASM/Worker 打包、输出节点、取消清理和再次打开均正常。
