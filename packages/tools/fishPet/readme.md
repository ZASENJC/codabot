# 大肥鱼桌宠（`@coda/tool-fish-pet`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"fishPet"` |
| 包名 | `@coda/tool-fish-pet` |
| `displayName` | `"大肥鱼桌宠"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"`（仅限插件代码，视觉素材许可详见“仓库与许可”章节） |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` | `{ fishPet: "src/fishPetCard.vue" }`（`configComponent: false`） |
| 构建产物与运行目录 | `build/tools/fishPet.tool.js` / `data/tools/fishPet.tool.js` |

## 功能职责

提供大肥鱼桌面伴侣与电子养成工具，支持工作状态联动、Token 投喂升级、摸头戳脸互动、傲娇台词气泡、对话内动态桌宠卡片（`src/fishPetCard.vue`）以及本地透明角色桌宠悬浮窗。

## 接口与能力

注册单个工具 `fishPet`，按 `action` 分发操作：

| `action` | 说明 | 主要参数 |
| --- | --- | --- |
| `status` | 查看饱食度、心情、精力、等级与近期事件日志 | 无 |
| `feed` | 投喂 Token 小鱼干，增加饱食度、心情与经验值 | `tokens`（默认 `500`）、`foodLabel` |
| `setMood` | 更新大肥鱼心情与台词 | `mood`、`bubbleText` |
| `sayBubble` | 显示短气泡台词 | `bubbleText`、`mood` |
| `interact` | 摸头、戳脸、吐泡泡、哄睡或叫醒 | `interactionType`（`pat` / `poke` / `bubble` / `nap` / `wake`） |
| `activity` | 同步当前工作或冲浪阶段 | `activityType`（`thinking` / `reading` / `writing` / `executing` / `idle` / `surfingQq` / `surfingBili`）、`taskDetail` |
| `openOverlay` | 打开透明角色桌宠并返回本地同步地址 | 无 |
| `closeOverlay` | 关闭透明角色桌宠和本地同步服务 | 无 |

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `petName` | `input` | `桌宠昵称` | `"大肥鱼"` | 桌面伴侣与状态卡片中显示的宠物名称 |
| `appetiteRate` | `inputNumber` | `胃口消耗速率` | `5` | 每小时自然消耗的饱食度基准值（`1`–`20`，步长 `1`） |
| `autoOverlay` | `switch` | `自动开启桌宠` | `false` | 调用大肥鱼工具时自动显示透明角色桌宠 |
| `overlayPort` | `inputNumber` | `本地伴侣窗端口` | `19830` | 本地轻量桌宠悬浮页监听的 `127.0.0.1` 端口号（`1024`–`65535`） |

## 运行环境与边界

- 仅在桌面后端运行；养成状态保存在当前工作区 `.fishPet/state.json`。
- 透明角色桌宠在 Windows 下由独立 STA 原生宿主绘制带 alpha 的角色窗口，初始状态、SSE 与互动只监听本机 `127.0.0.1`（端口被占用时回退系统可用端口），插件 `dispose()` 时关闭本地服务与窗口。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/fishPet typecheck
bun run --cwd packages/tools/fishPet build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/fishPet.tool.js`。三视图精灵预处理脚本为 `bun packages/tools/fishPet/prepareSprites.ts <素材库目录>`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- **代码许可（`license`）**：插件 TypeScript/Vue 源码采用 `MIT` 许可（交互设计参考 [1190fasheqi/dafeiyu-pet](https://github.com/1190fasheqi/dafeiyu-pet)、[RYANFFY/deepseek-dafeiyu-pet](https://github.com/RYANFFY/deepseek-dafeiyu-pet)、[QCYTSN/ds-local-pet](https://github.com/QCYTSN/ds-local-pet)，未导入 DS Local Pet 的付费姿势或动作帧）。
- **角色视觉素材许可（不适用代码的 `MIT` 许可）**：`src/petSprites.json` 内联的三视图角色素材派生自 `reference/gengjing-gengjing-064-2b9efce369.webp`（原图署名：知乎 @阿蓉，收录于 [aigengtu.com](https://aigengtu.com/)，[原图链接](https://img.aigengtu.com/meme/064.webp)）。按 `prepareSprites.ts` 中的 `attribution.license` 声明：**属社区二创，视觉权利归原作者；仅限非商业粉丝向使用，商用需另行确认授权；图片素材不适用项目代码的 MIT 许可**。
