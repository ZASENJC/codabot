# 品牌与平台图标资源（`brand`）

本目录集中存放 Coda Bot 各平台应用图标、字标与设计源文件（`brand/logo/`），供桌面外壳（`apps/desktop/shell`）与移动端构建脚本（`apps/desktop/mobile`）生成平台图标。原生 iOS 的 [Icon Composer 图层](../apps/ios/app/appIcon.icon/icon.json)使用 `logo/mark/logoMark.svg` 的副本。官网（`apps/site`）与协作空间 Worker 的公开页（`apps/workspace/src/brandMark.ts`）手工复制其中的标志，换图时一并替换。

| 子目录 | 内容 |
| --- | --- |
| `logo/source/` | 原始矢量与高分辨率母版资源 |
| `logo/icon/`、`logo/mark/` | 通用应用图标与品牌图形标记 |
| `logo/macos/`、`logo/windows/`、`logo/android/`、`logo/web/` | 各平台专用尺寸、圆角遮罩与打包格式图标资源 |

视觉与品牌色彩规范以 [`docs/designSystem.md`](../docs/designSystem.md) 为唯一依据。
