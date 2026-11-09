# 音频节点（`@coda/node-audio`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"audioNode"` |
| 包名 | `@coda/node-audio` |
| `displayName` | `"音频"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.audioNode` / `build/nodes/audioNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

在工作台中导入、试听本地音频素材（非空且不超过 `100 MB`），提供音频剪辑、变速变调、格式转换、频谱分析与语音转文本，并将音频作为 `AUDIO` 参考输出给下游节点。同时向其他节点公开导出 `./audioPlayer` 与 `./audioActions` 子组件。

## 接口与能力

1. **连接端口（`handles`）**：
   - `audio`（`source`，`"AUDIO"`）：输出当前音频素材 `{ url, mimeType }`。
2. **注册的节点函数（`nodeTools.register`）**：
   - `setAudio`：接收工作区相对路径 `path` 与 `mimeType`（`/^audio\/[a-zA-Z0-9.+-]+$/`），校验文件存在且大小不超过 `100 MB` 后设为当前节点的 `AUDIO` 输出。

## 配置规则

- `configRules: []`：本节点无独立配置项。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`，桌面端与线上 Web 工作台均可加载运行。
- 文件读写通过 `useNode().files` 固定在当前工作区（线上 Web 经浏览器 File System Access API 本地目录适配器执行）；音频编辑结果导出为新文件或新节点，不覆盖原音频素材。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/audioNode typecheck
bun run --cwd packages/nodes/audioNode build
```

执行 `bun run --cwd packages/nodes/audioNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/audioNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
