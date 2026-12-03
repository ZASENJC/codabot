# 图片预览扩展（`@coda/ext-image`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"ext"` |
| `id` | `"ext-image"` |
| 包名 | `@coda/ext-image` |
| `displayName` | `"图片"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| `resourceKind` / `extensions` | `"file"` / `["jpg", "jpeg", "png", "webp", "gif", "bmp", "svg", "avif", "ico"]` |
| 全局导出与构建产物 | `window.codaExts["ext-image"]` / `build/ext/ext-image.umd.js`（开发同步至 `data/ext/`） |

## 功能职责

在文档页中预览工作区内的 JPG、JPEG、PNG、WebP、GIF、BMP、SVG、AVIF 与 ICO 图片文件，支持窗口自适应缩放或按原始尺寸滚动查看。

## 接口与能力

- `resourceKind: "file"`，不设置 `text: true`（二进制文件预览）。
- 通过 `context.files.acquireUrl(context.resource.path)` 获取共享 Blob URL，并在资源路径切换或组件卸载时调用 `release()` 释放引用。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `fitToWindow` | `switch` | `图片适应窗口` | `true` | 开启时图片缩放适应文档视口；关闭时按原始像素尺寸展示并支持滚动 |

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- 仅通过 `context.files.acquireUrl` 只读预览工作区图片，不修改原文件。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/ext/image typecheck
bun run --cwd packages/ext/image build
```

执行 `bun run --cwd packages/ext/image dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/ext/ext-image.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
