# 大肥鱼桌宠工具（`@coda/tool-fish-pet`）

本包提供 `fishPet` 工具插件：透明鲸鱼娘角色桌宠、Token 投喂养成与对话内可视化卡片。桌面默认只显示角色，不显示大卡片、等级栏、进度条或常驻操作按钮。

## 核心能力

- **伴侣状态（`activity` / `setMood`）**：工作阶段更新心情与短气泡；桌面常态为轻微呼吸，休息时减少动态，单击短弹跳，拖拽显示侧面，松开回正面。没有为每种心情虚构一套不存在的动作帧。
- **投喂与互动（`feed` / `interact` / `sayBubble`）**：保留 Token 投喂、升级、摸头、戳肚皮、休息和唤醒。业务状态存于工作区 `.fishPet/state.json`，自然衰减与养成规则不变。
- **透明桌宠（`openOverlay` / `closeOverlay`）**：Windows 由独立 STA 原生宿主绘制带 alpha 的 Q 版鲸鱼娘，约 240 逻辑像素高；不共享主窗口 Electrobun UI 线程，也不加载 WebView2。按住角色拖动，右键提供互动/状态/收起，气泡六秒后收起，透明区域不作为角色命中。初始状态、SSE 和互动均复用 `127.0.0.1` 服务，只有精灵加载与首次绘制成功才报告打开；关闭工具同时停止服务，菜单收起只关闭角色。端口被占用时回退到系统端口并复用该服务。
- **网页与对话展示**：本地网页同步改为角色和短气泡，可用右键或 Shift+F10 打开菜单；Coda 对话中的 `fishPetCard.vue` 仍展示工具结果，不是桌面常驻面板。

## 支持的操作（`action`）

| `action` | 说明 | 主要参数 |
| --- | --- | --- |
| `status` | 查看状态、等级与近期事件日志 | 无 |
| `feed` | 投喂，增加饱食度、心情与经验值 | `tokens`（默认 `500`）、`foodLabel` |
| `setMood` | 更新心情与台词 | `mood`、`bubbleText` |
| `sayBubble` | 显示短气泡 | `bubbleText`、`mood` |
| `interact` | 摸头、戳肚皮、吐泡泡、休息、唤醒 | `interactionType` |
| `activity` | 同步当前工作阶段 | `activityType`、`taskDetail` |
| `openOverlay` | 打开透明角色桌宠并返回同步地址 | 无 |
| `closeOverlay` | 关闭桌宠和本地同步服务 | 无 |

## 素材与来源

角色来自用户提供的 `dafeiyu-assets/reference/gengjing-gengjing-064-2b9efce369.webp`，原图画面署名知乎 @阿蓉，[收录来源](https://aigengtu.com/)，[原图](https://img.aigengtu.com/meme/064.webp)。原素材清单注明社区二创、非商业粉丝向使用，商用需另行确认授权；图片不适用代码的 MIT 许可。角色视觉权利归原作者，裁切和抠图不改变其权利。

`prepareSprites.ts <素材库目录>` 使用项目已有 Photon 处理三视图，派生 PNG、深浅底预览和来源清单保存到素材库 `prepared/codaPet/`；`src/petSprites.json` 内联三张精选 PNG 与来源信息，插件和安装版不依赖素材库绝对路径。原文件与素材库索引保持不动。

交互参考：[原始大肥鱼桌宠](https://github.com/1190fasheqi/dafeiyu-pet)、[DeepSeek 大肥鱼桌宠](https://github.com/RYANFFY/deepseek-dafeiyu-pet)、[DS Local Pet](https://github.com/QCYTSN/ds-local-pet)。这些项目代码标为 MIT，但 DS Local Pet 的视觉资产另有许可说明；本次未导入其付费姿势或动作帧。
