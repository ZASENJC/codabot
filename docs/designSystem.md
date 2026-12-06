# Coda 设计规范 v2.0（定稿）

全产品家族前端的唯一视觉与交互依据。v2.0 在保留 v1.x「克制中性底 + 单一强调色 + 同心圆角 + 实体陪伴温度」核心基因的基础上，面向 **Coda Bot / Coda for Work / Coda Harness / Coda for Science** 四大产品家族完成系统升级：确立 **微暖纸白 × Flexoki Black 暖墨暗底 × Flexoki 沉稳油墨红** 双模式色彩体系；升级 **Google Sans（西文/数字）+ MiSans（中文）+ 学术衬线** 排版系统；明确 **全局零 Emoji**、**全站卡片统一 12px 圆角**、**无顶沿细线 / 无侧栏选中竖条 / 无标题分隔细线** 与 **菜单选项 2px 呼吸间距及单激活互斥** 规则；延续无外框纯底板键盘焦点（D15）与悬浮按钮 `scale(1.08)` 手感（D25）；补齐 `macGlass` 双态材质、三档 `linear()` 物理弹簧、自有 UI 原语清单，以及 Coda Harness 与 Coda for Science 专章。

- **数值真值**：统一由单一真值包 `packages/tokens`（`@coda/tokens`，D54）导出 `tokens.css` / `autoDark.css` / `index.ts`，由 `apps/desktop/web` 与 `apps/site` 直接消费；`apps/desktop/web/src/assets/main.scss` 仅保留桌面/移动运行壳层、`macGlass` 双态材质与全局弹窗/设置版式，`apps/site/src/styles/tokens.css` 仅保留官网展示档 token，不再多处复制维护。
- **改规范的方式**：先改本文与 §16 决策，再改 token 文件与组件；改数值时同步写变更记录。对比度按 WCAG 2.x 相对亮度公式计算（sRGB → 线性 → `L = 0.2126R + 0.7152G + 0.0722B`，比值 `(L1 + 0.05) / (L2 + 0.05)`），半透明填充先按 alpha 合成到实际底色再算，保留两位小数；并以 APCA (Lc) 作感知辅助校验。所有新增或变更的视觉规范必须同步给出**浅色（Light）与深色（Dark）双模式**完整定义。

## 变更记录

### v2.0（2026-12-02，定稿）

- **色彩双模式重塑（D43、D55）**：浅色基底调整为微暖纸白 `#F7F6F4`；深色全面对齐 **Flexoki Black** 暖墨暗底（`#100F0F` 主底 → `#1C1B1A` 950 面板/卡片 → `#282726` 900 浮层/菜单，正文用护眼暖白 `#CECDC3` 11.98:1 AAA）；红色体系全面升级为 **Flexoki 沉稳油墨红 50–900**（Light 600 `#AF3029` 白字 6.41:1 / Dark 400 `#D14D41` / Dark 文字 300 `#E8705F`，危险态同源但永不实心且必带线性图标）；双模式统一引入 `0.5px` 顶部受光棱线 `--uiSurfaceRim` 与 `color-mix(in oklch, ...)` 混色。
- **双轨主操作（D44）**：新增墨色主按钮 `--uiInkFill`（浅 `#191816` / 深 `#CECDC3`）承担保存、确认、继续、新建、发送等高频常规主动作；油墨红 `#AF3029` 收缩为核心点火动作（运行/生成/下载/模块启用）并配 `--uiBrandRim` 顶光。
- **字体与合规体系（D45）**：西文与数字升级为开源 **Google Sans / Google Sans Flex**（SIL OFL 1.1 免费商用），中文升级为 **MiSans**（全球免费商用，嵌入软件须在关于页署名且严禁修改字形文件）；学术衬线 `--uiFontSerif` 保持并正式纳入规范；补齐大字光学负字距、`text-wrap`、`text-autospace` 与 `prose 15/25` 档位。
- **纯净去线、统一圆角与形制分工（D43、D46、D53）**：**全局所有卡片严格统一 `12px`（`--uiRadiusMd`）圆角**；单行输入与表单选择器改用 `10px` 软矩形（`--uiRadiusControl`，`dense` 用 `8px`），行动按钮与导航保持 `full` 胶囊；**严禁卡片顶沿细线、严禁侧栏选中竖条、严禁标题栏与下方卡片间加细线分割**，统一以 `16px`（标题→卡片）/ `12px`（卡片↔卡片）间距分层；300–360px 确认框保留竖卡，设置中心等复杂工作窗解绑为桌面 `720–860px` 左导览双栏。
- **菜单防重合与无框交互（D15、D25、D47）**：菜单、下拉与单列高亮列表统一保留 **`2px`（`--uiSpace2`）相邻行间距**（分割线 `margin: 4px 9px` 净距仍为 `6·1·6`）、**单一激活高亮互斥**与选项行零外投影；**延续 D15 无外框纯底板键盘焦点（不加光学焦点环）**；**保留 D25 悬浮按钮 `scale(1.08)` / 按下 `scale(0.94)`**；升级 CSS `linear()` 三档真实阻尼弹簧、油墨红 AI 思考微脉冲与 View Transitions API；正式收编 `html.macGlass` 双态材质（D49）。
- **全局零 Emoji 与四大产品家族（D50–D52、D54、D56）**：**全局严禁任何 Emoji 图标**，统一使用 Tabler 单色线性 SVG；Coda Bot 沿用现有二次元圆形头像（`codaAvatar.svg`），**重绘 Coda for Work**（双节点贝塞尔工作流 Mark），新增 `harnessMark`、`scienceMark` 与**左侧垂直居中竖向一级入口胶囊**（Y 轴共享滑动高亮与 `--modeSwitchRailOffset` 避让契约，D56）；新增 **§11.11 Coda Harness**（`dense 28px` 密度与 Diff 语义色）与 **§11.12 Coda for Science**（入口减噪、衬线阅读与无顶线三阶段圆桌）；正式收录 `components/ui/` 自有 UI 原语，Element Plus 降为兼容映射层，补齐 `--uiSpace10` 与模式层 z-index token，落地 `@coda/tokens` 单一真值包。

- **输入框深色聚焦态修订（2026-12-03）**：新增语义 token `--uiInputFocusBg`（浅 `#FFFFFF` / 深 `#3C3B38`，对 `#282726` 弹窗底亮度比 `1.33`，正文对比度 `7.01:1 AAA`、占位符 `3.04:1`）与 `--uiInputFocusShadow`（浅 `--uiSurfaceRim, --uiShadowNode` / 深增强受光棱线 + `--uiShadowNode`），修复深色浮层/弹窗中聚焦输入框切回 `--uiBgElevated` 时反而比未聚焦态更暗并塌入背景的层级倒挂，继续保持无外环（D15）与 `--uiBrand` 光标。
- **Science 对话框上方情境化五态矢量进度条（2026-12-04）**：在 Coda for Science 输入浮岛正上方引入 `md 12` `bgNode` 状态条，以 `24×24`（`stroke-width: 2`、`textPrimary`）单色几何矢量动画对应当前实时阶段（`点阵下落` 思考推演、`书本翻页` 论文检索与文稿研读、`像素扫描` 科研绘图与视觉 OCR、`地球自转` 信源拉取与圆桌并发互评、`流式文本` 回复输出与改稿撰写），支持 `prefers-reduced-motion` 静态定格与后台零开销停转。
- **四产品共用对话栏思考强度横向滑块与最高档像素虹彩动效（2026-12-05）**：新增 `apps/desktop/web/src/components/thinkingSlider.vue`（经 `messageInput.vue` 服务 Coda Bot 桌面/移动端、Coda for Work 与 Coda Harness，并经 `ScienceHost` v3 注入 `@coda/science` 的 `composerBox.vue`）。点击对话栏右侧思考胶囊无多余外层底板、默认居中对齐按钮并在其上方 `24px` 处弹出紧凑型单一横向胶囊滑块（`38px` 高、`38px` 槽宽，弹出后通过 `popoverPanel` 的 `lockPosition` 锁定位置、不随触发胶囊文字增减或滑块拖动而移动；仅含模型实际档位、去除「默认」项，思考程度内嵌显示在滑块内，拖动带每档机械卡扣吸附、紧绷微拉蓄力、过界清脆脱扣回弹与端点内壁微压缩反馈）；内缩置底的进度颜色条（四边内缩 `6px`、`26px` 高）自左向右由暗到亮平滑过渡，常规各档滑块延续「关闭」态中性基调并覆盖在颜色条之上，以克制的光学折射与微弧高光呈现真实透叠层次；滑至模型最高思考档位时自动适配双色主题（浅色保持瓷白玻璃底 + 高饱和同色相 Bayer 像素点阵与深墨文字，深色切换为墨底 + 亮色 Bayer 像素点阵），触发 4×4 有序 Bayer 像素矩阵自右向左的翠绿→湖青→钴蓝→电紫虹彩扫光、短暂色差脉冲与沿胶囊轮廓流动的像素微光边（`prefers-reduced-motion` 定格单帧静态像素边，后台零开销停帧）。
- **会话归档倒计时可撤销通知动效（2026-12-06）**：新增 `apps/desktop/web/src/components/ui/archiveToast.vue` 并扩展 `toast.archive()`，在默认顶部居中通知位（`.toastContainer`）承接 Coda Harness 与 Coda for Science 的会话归档反馈（经 `ScienceHost` v4 同步注入 `@coda/science`）。完整还原五段拟物动效：中性胶囊开盖落入三张迷你文档 → 胶囊弹簧延展并切至既有 `--uiWarning*` 语义色体系（`--uiWarningTint` / `--uiWarningText` / `--uiWarningIcon` + `oklch` 混色，浅/深双模式原生适配）、文字竖向卷轴滚入「已归档 ▪ 撤销」并围绕箱体渲染 12 点顺时针消退的同心圆环倒计时（悬停与键盘聚焦自动暂停、D15 无外环纯底板悬停反馈）→ 点击「撤销」原地反向开盖弹出文档并恢复中性「已撤销」后淡出；倒计时自然结束则收窄胶囊、提手横杠变形绘制箱内对勾定格「已归档」后淡出（完整适配 `prefers-reduced-motion`）。
- **Coda Harness 升级为三栏悬浮停靠工作台（2026-12-05，与远程 VPS 侧边栏融合）**：对齐 §11.12 Science 三栏停靠卡骨架升级 `packages/harness/`（`HarnessHost` v5），整屏继承 `--uiBgApp` 衔接 `macGlass` 与左侧 `--modeSwitchRailOffset`：左栏（默认 `248px`，可拖拽 `200–400px`）采用 `md 12` `bgSurface` 悬浮卡聚焦多工程切换、活跃工程历史会话与子 Agent 导航；中栏（`≥ 360px`）保留通透对话舞台与单行顶栏（含对话标题双击重命名、镜像状态标记、重连胶囊与可点击 Git 分支切换胶囊）；右栏（默认 `440px`，可拖拽 `320–780px`）采用可扩展下划线 Tab 停靠卡承载「文件」（多标签带行号 CAS 编辑器与媒体预览，窄屏弹层目录、宽屏左代码右可收起/调宽目录）、「变更」（原生 `/api/harness/git/{status,diff,branches,checkout}` 单行号自动折行可展开上下文 Diff 与分支切换，窄屏弹层、宽屏左 Diff 右可收起/调宽目录）、「记忆」（`memoryPanel`），并在预览开关开启时接入「远程」终端与「远端文件」标签（空态页保留「连接远程 VPS」与停靠远程侧边栏），同时支持 `Cmd/Ctrl+K` 居中全局快速搜索弹窗、中右互换、右栏一键放大（`Cmd/Ctrl+Shift+M`）并从右侧滑出保活对话抽屉与 `≤ 1100px` 窄屏左右侧滑抽屉。

- **设置 → 账号近一年 Token 活跃度热力图（2026-12-06）**：新增 `apps/desktop/web/src/components/settings/panels/tokenUsageActivity.vue`（仅在桌面与移动端「设置 → 账号」展示，不出现在紧凑登录弹窗中），经 `GET /api/usage/activity` 读取 `<data>/dailyUsage.json`（保留 380 天）汇总的近 53 周每日文本模型 Token 消耗；采用 `md 12` 圆角暖炭黑煤火底面（`#151413` / 深色 `#141312`）与 Ember 5 阶渐亮色板（`#22201E` → `#431A15` → `#7E291D` → `#C44F2D` → `#F7AD7D` 柔光），消耗越多越明亮，支持首次加载左向右对角渐亮波纹、悬停/键盘焦点共享浮层详情卡及 `prefers-reduced-motion` 静帧。

### v1.2（2026-11-06）

- **官网**：新增 §11.9 与 D36，适用范围加入 `apps/site`；语义 token 多一处副本。
- **官网重构（2026-11-11）**：首屏改为标题 + 下载按钮 + 品牌线稿形象，取消模式分屏、模式跳转与分区进入动效；主按钮增加首屏下载与“你的设备”一行（D37）。
- **Work 首页**：新增 §11.8。底部 Dock 与「项目」对话框取消，四角改为悬浮按钮；项目分幻灯片与排列两种展示；还没有项目时与 Coda 新建页同一版式（D32–D35）。
- **Work 标记**：模式标记从 `IconLayoutGrid` 改为自绘 `workMark`（D33，v2.0 已按 D52 重绘去终端符）。
- **悬浮按钮**：共用全局类 `.floatButton`；键盘焦点按 §12 用 brandTintStrong 底板，不画外框环。
- **昨日用量小票（2026-11-13）**：新增 §2.5 固定白纸 `.uiPaperSurface`（D38）；§11.6 新增「昨日用量」胶囊、打印口出纸与撕下的小票、分享图与合成音效（D39）。
- **字符潮汐固定内置参数（2026-11-16）**：「设置 → 通用 → 界面」删除 8 个字符潮汐调参滑杆与恢复按钮，背景固定使用内置默认参数（D40）。
- **设置引导（2026-11-21）**：新增 §11.10 与 D42。本机设备首次启动先显示 macOS 原生四周渐隐毛玻璃启动字标「Coda.」，再在真实界面上叠五页引导窗，继续键用墨色实心中性胶囊，品牌主按钮只给工作台「下载并启用」。

### v1.1（2026-11-06）

- **形式**：原 PDF 转为可维护 Markdown，原稿已移出公开仓库；对齐 Coda Bot 现状，重建决策表（§16），补齐弹簧动效、Coda 对话界面、竖向卡片弹窗与已知偏差（D21–D31）。

### v1.0（定稿）

- D1–D20 全部定稿：取消用户自定义主色和圆角滑杆；TDesign 直接移除；复制、剪切粘贴一律取新编号。

## 0. 范围与约定

- **适用范围**：`apps/desktop/web`（Coda Bot 桌面、独立桌面 App、Android、设备互联、线上 Web 与跨端接力共用）、三大前端模块包（`packages/workbench`、`packages/harness`、`packages/science`）、`packages` 中带界面的 `nodeScaffold`、`nodeShared`、`nodes` 与插件组件，以及官网 `apps/site`（展示差异见 §11.9）。全端共用同一套 `--ui*` 语义 token（D14、D54）。
- **组件底座边界**：
  - `apps/desktop/web` 与产品模块包以 `apps/desktop/web/src/components/ui/` 的**自有 UI 原语**为第一标准（§15.2）；Element Plus 仅保留为遗留组件与 `@form-create/element-ui` 的兼容映射层（§15.3），新界面不再新增 Element Plus 依赖。
  - `apps/site` 只用 Vue 3 / 原生语义 HTML 元素，不引入任何第三方 UI 组件库（§15.5）。
- **命名与真值**：token 以 CSS 变量提供，前缀 `--ui`，命名 `lowerCamelCase`（D12）；组件只引用语义 token，原始色值只存在于 token 文件。

## 1. 设计原则

1. **功能优先**：每个视觉元素都要说得出帮用户完成了什么，说不出就删掉。
2. **纸白与墨黑为底，油墨红只做焦点与语义**：界面以微暖纸白与 Flexoki Black 暖墨暗底为主调；常规高频主操作用墨色实底（D44），沉稳油墨红只出现在核心点火主按钮、激活指示、危险淡底提示与小面积图形上（D55）。
3. **无硬框、无多余装饰线**：不画 1px 平面外框，**不画光学焦点环**（D15），**严禁在任何圆角卡片顶沿贴附被圆角裁切的细线/色条、严禁在侧栏导览选中项左侧加竖条、严禁在标题栏与下方卡片之间画横线分割**。组件靠表面亮度阶梯、统一留白间距、柔和阴影与 `0.5px` 顶部受光棱线（`--uiSurfaceRim`）建立清晰体积感；唯一保留的平面细线是停靠面板之间的分隔、菜单内分组分割线与设置行间细线。
4. **状态只改底板**：悬停、键盘焦点、选中一律以底板变化表达，不改变占位尺寸、不加描边环（例外只有 Coda 实体卡牌悬停上浮、Work 首页项目卡上浮，以及悬浮按钮 `.floatButton` 悬停放大 `scale(1.08)` / 按下 `scale(0.94)`，D25、D34）。
5. **全局零 Emoji**：**全仓界面、按钮、菜单、徽章、卡片与提示严禁使用任何 Emoji 图标或杂乱 Unicode 符号**；图形表达统一采用 `@tabler/icons-vue` 单色线性 SVG 或四大产品几何 Mark（D52）。
6. **形制统一且有分工**：**全局所有卡片严格统一 `12px` 圆角（`--uiRadiusMd`）**；浮层容器 `18px`；单行输入 `10px`（`dense` `8px`）；行动按钮、导航胶囊与徽章 `full`（D46）。
7. **深浅色同等雕琢**：每个 token 同时定义浅色与深色取值并分别实测对比度，浅色还原纸本印刷呼吸感，深色还原 Flexoki Black 护眼墨感。
8. **性能即手感**：常规动画只动 `transform`、`opacity`（整层切换另允许 `clip-path` 与 View Transitions）；画布节点不做阴影或尺寸动画，远景缩小时降级渲染，窗口实时缩放（`macLiveResizing`）自动暂停离屏模糊。
9. **一核四韵**（D50–D52）：Coda Bot、Work、Harness、Science 共用同一视觉核心，仅在受控密度档、学术衬线与领域语义色上做气质微分。

## 2. 颜色系统（浅色暖纸 × 深色 Flexoki Black × Flexoki 油墨红）

### 2.1 中性色：表面与填充（D43）

浅色底色注入微暖纸感，消除冷锌灰与暖油墨红的色温割裂；深色全面对齐 **Flexoki Black** 体系（主底 `#100F0F` Black → 面板/卡片 `#1C1B1A` 950 → 浮层/菜单 `#282726` 900），告别泛蓝冷黑底与同阶粘连。

| Token | 浅色 Light | 深色 Dark（Flexoki Black） | 用途与层差说明 |
|---|---|---|---|
| `--uiBgCanvas` | `#F7F6F4` | `#100F0F`（Black / BG） | 应用底色、画布底色 |
| `--uiBgSurface` | `#FFFFFF` | `#1C1B1A`（950 / BG-2） | 停靠面板、侧栏（浅对 canvas 1.08；深对 BG 1.11） |
| `--uiBgNode` | `#FFFFFF` | `#1C1B1A`（950 / BG-2） | 全局卡片与画布节点（按 Flexoki 规范卡片用 950，叠 `--uiSurfaceRim` 与阴影） |
| `--uiBgElevated` | `#FFFFFF` | `#282726`（900 / UI） | 菜单、下拉、弹出层、对话框、高一级收束卡（深对 950 卡片 1.15 清晰分层） |
| `--uiInputFocusBg` | `#FFFFFF` | `#3C3B38` | 输入框 / 选择器聚焦抬起底色（浅白抬起；深对 900 浮层 1.33，避免与 `#282726` 弹窗融底，正文 7.01:1 AAA） |
| `--uiBgFixedWhite` | `#FFFFFF` | `#FFFFFF` | 恒定白底：二维码卡片、品牌标志底板、固定白纸小票 |
| `--uiFillSubtle` | `rgba(25,24,22,0.035)` → 白底 `#F7F7F7` | `rgba(255,252,240,0.04)` → 900 上 `#32312F` | ghost 悬停、菜单选中项、列表选中、微弱内嵌块 |
| `--uiFillDefault` | `rgba(25,24,22,0.06)` → `#F1F1F1` | `rgba(255,252,240,0.07)` → `#383735` | 次要按钮、输入框底板、菜单项悬停、双栏导览选中底板 |
| `--uiFillStrong` | `rgba(25,24,22,0.095)` → `#E9E9E9` | `rgba(255,252,240,0.11)` → `#42413E` | 次要按钮悬停、当前工具、输入框悬停 |
| `--uiCanvasDot` | `#D6D3CD` | `#282726`（900） | 画布点阵 1px 装饰点 |
| `--uiTerminalBg` | `#F3F2EE` | `#100F0F`（Black） | Coda Harness 终端输出块中性底板 |

三档填充对浅色白底亮度比分别为 `1.07 / 1.13 / 1.21`，对深色 `bgElevated` 为 `1.12 / 1.23 / 1.40`。`fillStrong` 上只放 `textPrimary`、`textSecondary` 和图标，不放 `textTertiary`。

### 2.2 中性色：文字、分隔线与刻度

| Token | 浅色 Light | 浅色对比度（canvas / surface / 悬停 `#F1F1F1`） | 深色 Dark（Flexoki Black） | 深色对比度（BG `#100F0F` / 950 `#1C1B1A` / 900 `#282726`） |
|---|---|---|---|---|
| `--uiTextPrimary` | `#191816` | 16.43 / 17.74 / 15.73 | `#CECDC3`（200 / TX） | 11.98 (AAA) / 10.77 / 9.33（护眼暖白，不刺眼） |
| `--uiTextSecondary` | `#55534E` | 7.11 / 7.68 / 6.81 | `#9F9D96`（400 / L70） | 7.05 / 6.34 / 5.49 |
| `--uiTextTertiary` | `#6B6963` | 5.08 / 5.49 / 4.87 | `#878580`（500 / TX-2） | 5.19 (AA) / 4.67 / 4.04（菜单悬停行内提亮至 `#9F9D96`） |
| `--uiTextDisabled` | `#A29F99` | 2.44 / 2.64 / — | `#575653`（700 / TX-3） | 2.61 / 2.34 / 2.03 |
| `--uiBorderControl` | `#84817A` | 3.60 / 3.89 / 3.45 | `#6F6E69`（600 / L54） | 3.75 / 3.37 / 2.92（浮层内控件边界用 `#787670` 达 3.28） |
| `--uiBorderDefault` | `#E2E0DB` | 1.22 / 1.32 / — | `#403E3C`（800 / UI-3） | 1.80 / 1.62 / 1.40（仅停靠面板之间） |
| `--uiBorderSubtle` | `#EEECE8` | 装饰 | `#343331`（850 / UI-2） | 1.52 / 1.36 / 1.18（仅菜单分割线与设置行间） |
| `--uiTickIdle` | `#BAB7B0` | 1.85 / — / — | `#403E3C`（800） | 1.80 / — / — |
| `--uiTickActive` | `#55534E` | 7.11 / — / — | `#9F9D96`（400） | 7.05 / — / — |

文字目标 `≥ 4.50`，表达状态的图形与控件本体边界目标 `≥ 3.00`。`--uiTickIdle` / `--uiTickActive` 只用于 Coda 对话定位条刻度（悬停项用 `textPrimary`，D41）。`borderStrong` 保持废弃。

### 2.3 双轨主操作：墨色主操作 + Flexoki 沉稳油墨红（D44、D55）

**A. 墨色主操作（Ink Primary，常规高频主按钮，D44）**

| Token | 浅色 Light | 深色 Dark | 用途与实测对比度 |
|---|---|---|---|
| `--uiInkFill` | `#191816` | `#CECDC3`（200） | 常规主按钮底色（保存、确认、继续、新建、发送）；浅 17.74 / 深 11.98（暖白不刺眼） |
| `--uiInkFillHover` | `#2E2D29` | `#E6E4D9` | 悬停；浅 13.78 / 深 15.00 |
| `--uiInkFillPressed` | `#100F0E` | `#B7B5AC`（300） | 按下与键盘焦点；浅 19.15 / 深 9.31 |
| `--uiTextOnInk` | `#FFFFFF` | `#100F0F`（Black） | 墨色主按钮上的文字与图标 |

**B. Flexoki 沉稳油墨红原色阶（OKLCH 核心 `50.4% 0.165 28°`，D55）**

全面取代刺眼数码红 `#FF3D24` / `#EF4444` 与易发闷的 `#D02E19`，全仓红色统一源自 Flexoki Red 十阶：

| 阶位 | 色值 | 对 `#FFFFFF` | 对 `#100F0F` / `#1C1B1A` | 角色定位 |
|---|---|---|---|---|
| `red-50` (L93) | `#FFE1D5` | 1.22 | 15.20 / 14.18 | 浅色强淡底 / 危险悬停淡底 / 按钮焦点底板 |
| `red-100` (L88) | `#FFCABB` | 1.44 | 12.90 / 12.04 | 浅色 Diff 删除词级高亮 |
| `red-200` (L78) | `#F89A8A` | 2.13 | 9.10 / 8.17 | 深色危险文字、深色 Diff 删除文字 |
| `red-300` (L68) | `#E8705F` | 3.07 | 6.30 / 5.66 | 深色品牌文字与链接（900 浮层上仍达 4.91） |
| `red-400` (**DARK**) | `#D14D41` | 4.33 | 4.42 / 3.97 | 深色品牌图形、开关、未读点、深色危险图标 |
| `red-500` (L55) | `#C03E35` | 5.27 | 3.63 / 3.26 | 浅色品牌图形与开关；深色点火按钮悬停（提亮） |
| `red-600` (**LIGHT**) | `#AF3029` | 6.41 | 2.98 / 2.68 | **浅/深品牌实心点火主按钮**（白字 6.41）、浅色品牌文字与危险图标 |
| `red-700` (L45) | `#942822` | 8.12 | 2.36 / 2.12 | 浅色点火按钮悬停、深色按下、浅色危险与 Diff 删除文字 |
| `red-800` (L36) | `#6C201C` | 11.28 | 1.70 / 1.53 | 浅色点火按钮按下与键盘焦点 |
| `red-900` (L26) | `#3E1715` | 15.53 | 1.24 / 1.12 | 深色强淡底 / 危险悬停淡底 / 按钮焦点底板 |

**C. 品牌语义映射**

| Token | 浅色 Light | 深色 Dark | 用途与实测对比度 |
|---|---|---|---|
| `--uiBrand` | `#C03E35` (`500`) | `#D14D41` (`400`) | 图形与指示：品牌句点、未读点、开关开启轨道、复选框选中底、进度条、激活指示条、输入光标、拖出连线、选区框、产品 Mark 焦点；浅对白 5.27 / canvas 4.88；深对 BG 4.42 / 950 3.97 / 900 3.44 |
| `--uiBrandFill` | `#AF3029` (`600`) | `#AF3029` (`600`) | 核心点火主按钮底色（运行/生成、官网下载、首次模块启用），白字 **6.41**；配 `--uiBrandRim` 顶光 |
| `--uiBrandFillHover` | `#942822` (`700`) | `#C03E35` (`500`) | 悬停：浅色变深（白字 8.12），深色提亮（白字 5.27） |
| `--uiBrandFillPressed` | `#6C201C` (`800`) | `#942822` (`700`) | 按下与键盘焦点；白字 11.28 / 8.12 |
| `--uiBrandRim` | `inset 0 0.5px 0 rgba(255,255,255,0.24)` | `inset 0 0.5px 0 rgba(255,252,240,0.20)` | 品牌实心按钮顶部微光，保持沉稳油墨质感 |
| `--uiTextOnBrand` | `#FFFFFF` | `#FFFFFF` | 品牌按钮上的固定白字 |
| `--uiBrandText` | `#AF3029` (`600`) | `#E8705F` (`300`) | 品牌文字与链接；浅对 surface **6.41** / canvas **5.93**；深对 BG **6.30** / 950 **5.66** / 900 **4.91** |
| `--uiBrandTint` | `#FCEEE9` | `#2C1514` | 品牌淡底；浅上 `#AF3029` **5.66**；深上 `#E8705F` **5.65** |
| `--uiBrandTintStrong` | `#FFE1D5` (`50`) | `#3E1715` (`900`) | 按钮键盘焦点底板与品牌强淡底；浅上 `#AF3029` **5.18**；深上 `#E8705F` **5.17** |

- **规则 1**：每个区域最多一个实心主按钮（日常高频操作优先 `ink`，真正触发核心生产/下载/点火的唯一动作才用 `brand`）。
- **规则 2**：品牌色不做大面积背景，大面积只能用 `--uiBrandTint` / `--uiBrandTintStrong`。

### 2.4 语义色与代码 Diff 语义色（浅 / 深双模式完整对照）

**通用语义色（淡底 + 深字 + Tabler 线性图标）**

| 角色 | 浅色 淡底 / 文字 / 图标 | 浅色对比度（文对底 / 图对底） | 深色 淡底 / 文字 / 图标 | 深色对比度（文对底 / 文对 950 / 图对底） |
|---|---|---|---|---|
| **danger（油墨红）** | `#FCEEE9` / `#942822` / `#AF3029` | 7.17 / 5.66 | `#2C1514` / `#F89A8A` / `#D14D41` | 8.15 / 8.17 / 3.96 |
| danger 悬停淡底 | `#FFE1D5` (`red-50`) | 文 6.57 | `#3E1715` (`red-900`) | 文 7.46 / 图 3.62 |
| **warning（75°）** | `#FEF2E1` / `#855904` / `#AB7302` | 5.54 / 3.51 | `#382811` / `#E4B572` / `#D49838` | 7.54 / 9.13 / 5.64 |
| **success（150°）** | `#E8F9EB` / `#057836` / `#059A46` | 5.12 / 3.38 | `#153320` / `#8ED09C` / `#62BB78` | 7.63 / 9.54 / 5.83 |
| **info（250°）** | `#EBF5FF` / `#0465AF` / `#0683DF` | 5.46 / 3.61 | `#152D42` / `#8CC3FC` / `#60AAF3` | 7.62 / 9.28 / 5.75 |

Token 名为 `--ui{Danger|Warning|Success|Info}{Tint|Text|Icon}`，另有 `--uiDangerTintHover`。

**危险色与品牌色隔离机制（D20、D55）**：两者同源 Flexoki 油墨红（避免浅粉红与暖油墨红的色相打架），依靠**严格的处理方式**彻底区分：品牌色用于实心点火按钮与图形焦点；**危险色永远只用「淡底 + 危险色文字 + 必带 Tabler 危险/删除图标」**，危险确认按钮也永不做实心填底。

**代码 Diff 语义色（用于 Coda Harness 与 Coda for Science 脚本 diff，D50）**

| Token | 浅色 淡底 / 词级高亮 / 文字 | 浅色对比度（行 / 词） | 深色 淡底 / 词级高亮 / 文字 | 深色对比度（行 / 词） |
|---|---|---|---|---|
| `--uiDiffAdd{Tint\|Strong\|Text}` | `#E9F8EE` / `#C7EED4` / `#0A6633` | 6.46 / 5.61 | `#172E20` / `#214630` / `#93DDA4` | 9.06 / 6.61 |
| `--uiDiffDel{Tint\|Strong\|Text}` | `#FCEEE9` / `#FFCABB` / `#942822` | 7.17 / 5.58 | `#2C1514` / `#4A1E1B` / `#F89A8A` | 8.15 / 6.69 |

### 2.5 固定白纸（D38）

小票这类实物纸张不随主题变化：深色主题下也是白纸黑字。纸张根元素加全局类 `.uiPaperSurface`，重设为浅色微暖纸本值（`--uiBgCanvas: #F7F6F4`、`--uiBgElevated: #FFFFFF`、`--uiTextPrimary: #191816`、`--uiBrand: #C03E35`、浅色三档填充与四档文字），纸上组件照常只引用语义 token；阴影不重设，跟随当前主题。

## 3. 节点色板、编号与跨产品身份色复用

每个新建节点拿到画布内递增、永不复用的编号 `serial`；颜色由编号推导：`colorIndex = ((serial − 1) × 5) mod 12`。相邻编号在色相环上相隔约 122°，任意连续 12 个编号颜色互不相同。颜色从不单独承载信息，编号徽章才是身份标识。

### 3.1 色板（12 色，D4）

色相从 65° 到 335°，步长 24.5°，完整避开油墨红所在的 5°–50°。每色四层：淡底 Tint、文字 Text、中间调 Mid、选中底板 Selected。

| # | 色名 | 浅 Tint / Text / Mid / Selected | 深 Tint / Text / Mid / Selected |
|---|---|---|---|
| 0 | 琥珀 amber 65° | `#FEE9D4` `#7A4702` `#B37736` `#FFF4EA` | `#422B13` `#F4C89D` `#B67F46` `#342619` |
| 1 | 黄 yellow 89.5° | `#FAECC7` `#695200` `#A0822A` `#FDF6E3` | `#3A2F0F` `#E4CF98` `#A4893E` `#2F2816` |
| 2 | 黄绿 lime 114.1° | `#ECF1CB` `#555B03` `#858D38` `#F6F8E5` | `#303313` `#D0D79F` `#8B9348` `#292B19` |
| 3 | 绿 green 138.6° | `#DDF6D5` `#366228` `#639653` `#EEFBEA` | `#23361D` `#B9DDAE` `#6D9B5F` `#212C1F` |
| 4 | 翠绿 emerald 163.2° | `#D0F8E3` `#036546` `#399B73` `#E8FCF1` | `#143829` `#A4E1C3` `#4A9F7B` `#182E26` |
| 5 | 青绿 teal 187.7° | `#C8F8F3` `#01635D` `#0D9A92` `#E4FCF9` | `#073835` `#97E1DA` `#2CA097` `#102E2D` |
| 6 | 青 cyan 212.3° | `#CCF5FE` `#02606F` `#0197AC` `#E6FAFF` | `#07373F` `#96DFEE` `#2C9CB0` `#102D33` |
| 7 | 天蓝 sky 236.8° | `#DBF0FF` `#005C84` `#388FC0` `#EDF8FF` | `#143446` `#A2D9FC` `#4995C1` `#182B37` |
| 8 | 蓝 blue 261.4° | `#E3EDFF` `#35548C` `#6086C8` `#F1F6FF` | `#22304A` `#B9D2FE` `#6A8CC9` `#20293A` |
| 9 | 靛 indigo 285.9° | `#EBEBFE` `#514B8A` `#817CC5` `#F5F5FF` | `#2E2C48` `#CCCBFE` `#8783C6` `#282638` |
| 10 | 紫 violet 310.5° | `#F4E7FE` `#67447E` `#9B72B7` `#FAF3FF` | `#382943` `#E0C4F6` `#9F7BB9` `#2E2535` |
| 11 | 粉 pink 335° | `#FFE3F8` `#763E6B` `#AF6CA0` `#FFF1FC` | `#40263A` `#F1BFE5` `#B274A4` `#322330` |

- 生成参数（OKLCH）：浅色淡底 L 0.945 / C 0.05，文字 L 0.45 / C 0.10，中间调 L 0.62 / C 0.11；深色淡底 L 0.31 / C 0.05，文字 L 0.86 / C 0.075，中间调 L 0.64 / C 0.10。
- v2.0 实测复核：徽章文字对淡底最低 `6.17`（浅）/ `8.55`（深）；中间调对新画布最低 `3.18`（浅 `#F7F6F4`）/ `5.40`（深 `#100F0F`）；选中徽章两套主题均用 `--uiOnNodeSolid` (`#18181B`)，对中间调实底最低 `4.62 / 5.00`（D16）。
- **跨产品复用（D51）**：Coda for Science 异构多模型圆桌的 2–4 席位直接复用本色板（默认按席位序号取索引 `8 蓝 / 4 翠绿 / 0 琥珀 / 10 紫`），**仅作用于席位胶囊徽章与卡内圆角进度槽，严禁铺设卡片顶沿细线**。

### 3.2 节点色的呈现位置

| 位置 | 规格 |
|---|---|
| 编号徽章 | 标题栏最左侧；高 20、最小宽 20、左右内边距 6、圆角 `full`；字号 11/20、字重 600、`tabular-nums`；底为节点淡底，字为节点文字色；选中时换中间调实底 + `#18181B` 字（D16）。正文和 Agent 中引用写作 `#7` |
| 连接点 handle | 直径 10；未连接填节点底色 + 2px 中间调描边，已连接填中间调 |
| 连线（D6） | 默认取源节点中间调 1.5px；悬停、选中 2.5px，不加光晕；运行中 6 6 虚线流动；保留主题 / 自定义 / 隐藏模式作为设置项 |
| 正在拖出的连接线 | 1.5px `--uiBrand` 虚线 4 4；不可连接时变危险图标色 |
| 小地图 | 节点矩形填中间调，圆角 2；视口以外盖 bgCanvas 60% 遮罩，视口本身不画框 |
| 选中底板 | 整块卡片底板换成 `--uiNodeSelected`，同时编号徽章换中间调实底（D7、D16） |
| 运行进度（v2.0 更新） | **严禁在卡片顶沿或边沿贴附裁切细线**；运行中改为内容区内缩（左右各 `12px`）的 `3px` 圆角胶囊进度槽，填充节点中间调 |
| 分组节点 | 不编号、不着色：`bgNode` 上叠 `fillSubtle`，无描边，圆角 `md 12`，标题 12px `textSecondary` |
| 不使用节点色 | 标题文字、正文、大面积背景（选中底板除外） |

### 3.3 编号规则

| 操作 | 编号 | 说明 |
|---|---|---|
| 新建（菜单、拖入文件、Agent 工具创建） | 取 `nextNodeSerial` 后加 1 | 拖入多个文件按落点顺序连续取号 |
| 删除 | 号码作废，不回收 | 保证对话、日志里引用的 `#7` 永远指向同一个节点或不存在 |
| 撤销删除 / 撤销新建再重做 | 恢复原编号与原颜色 | 撤销不让 `nextNodeSerial` 回退 |
| 创建副本（⌘D）、复制粘贴、剪切粘贴 | 新编号、新颜色 | 忽略来源 serial，号码永不复用；剪切等于删除加粘贴，撤销剪切恢复原编号（D5） |
| 分组节点 `canvasGroup` | 不编号 | 分组是容器，不是工作节点 |
| 打开没有编号的旧画布 | 按 `nodes` 数组顺序从 1 补号 | `nextNodeSerial` = 最大编号 + 1，下次保存写入 |
| 加载时发现重复编号 | 保留先出现的，后者重新取号 | 防止手工合并文件造成冲突 |
| 用户手动改色 | 编号不变，写入 `colorIndex` 覆盖 | 节点右键菜单「节点颜色」子菜单提供 12 色 |

### 3.4 持久化

- 节点顶层 `serial: number`、可选 `colorIndex: number`（0–11），不放进 `data`。
- 画布级 `canvas.data.nextNodeSerial: number`。
- 颜色不落盘：按 `colorIndex ?? ((serial − 1) × 5) % 12` 计算，在节点根元素写入 `--uiNodeTint`、`--uiNodeText`、`--uiNodeMid`、`--uiNodeSelected`。

## 4. 字体与光学排版（D9、D23、D45）

### 4.1 字体选型、授权合规与字体栈

- **西文与数字：`Google Sans` / `Google Sans Flex`**（**SIL Open Font License 1.1 开源免费商用**，无需付费授权；支持免费商用、应用内嵌与网页分发，保留 OFL 版权声明且不单独售卖字体文件本身）。同类开源 OFL 备选：`Plus Jakarta Sans`、`DM Sans`、`Inter`、`Geist`。
- **中文正文与界面：`MiSans`**（**小米官方全球免费商用，允许嵌入桌面软件、App 与网页**）。合规硬约束：① 必须在应用「设置 → 关于 / 字体与开源声明」中**特别注明使用了 MiSans 字体**并保留版权许可声明；② **严禁二次修改或魔改字体文件轮廓**（桌面 Tauri / Android 可直接内嵌官方原版字体文件，线上 Web 与官网优先通过小米官方 HyperOS CDN 按 `unicode-range` 切片加载并保留系统字体回退）；③ 严禁单独转售或作为字体包再分发。
- **学术衬线：`--uiFontSerif` 保持**（Coda for Science 论文摘要、长文阅读与圆桌收束结论卡）。

```css
/* 界面主栈：西文与数字优先 Google Sans，中文优先 MiSans，末尾回退系统原生字体 */
--uiFontSans: "Google Sans Flex", "Google Sans", "MiSans", -apple-system, BlinkMacSystemFont,
  "SF Pro Text", "Segoe UI Variable Text", "Segoe UI", system-ui,
  "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei UI", "Noto Sans CJK SC", sans-serif;

/* 大标题与展示栈 */
--uiFontDisplayFamily: "Google Sans Flex", "Google Sans", "MiSans", -apple-system, BlinkMacSystemFont,
  "SF Pro Display", "Segoe UI Variable Display", "Segoe UI", system-ui,
  "PingFang SC", "Microsoft YaHei UI", sans-serif;

/* 学术与编辑部衬线栈（保持） */
--uiFontSerif: "New York", "Iowan Old Style", Georgia, "Songti SC", "STSong", "Noto Serif CJK SC", serif;

/* 等宽栈 */
--uiFontMono: ui-monospace, "SF Mono", "JetBrains Mono", "Cascadia Mono", Menlo, Consolas, monospace;
```

`:lang()` 覆盖繁中、日、韩、俄、法等语言栈时，一律保持**西文 `Google Sans` 在前、对应文种字体在后**，同步更新 `html[lang]`。

### 4.2 字号阶梯与光学字距

| 档位 | 字号 / 行高 token（均乘 `--uiFontScale`） | 值 | 字重 | 光学字距 | 用途 |
|---|---|---|---|---|---|
| caption | `--uiFontCaption` / `--uiLineCaption` | 11 / 16 | 400（徽章 600） | `+0.01em` | 徽章、时间戳、元指标 |
| label | `--uiFontLabel` / `--uiLineLabel` | 12 / 16 | 400 / 500 | `0`（全大写 `+0.04em`） | 辅助标签、说明、快捷键、`dense` 控件 |
| bodySm | `--uiFontBodySm` / `--uiLineBodySm` | 13 / 20 | 400 / 500 | `0` | 常规界面默认：菜单、按钮、输入框、节点内容（D9） |
| body | `--uiFontBody` / `--uiLineBody` | 14 / 22 | 400 | `0` | 阅读正文：对话消息、文档、对话框说明（D9） |
| prose | `--uiFontProse` / `--uiLineProse` | 15 / 25 | 400 | `0` | Science 文献对照、知识卡与圆桌收束长文阅读 |
| titleSm | `--uiFontTitleSm` / `--uiLineTitleSm` | 14 / 20 | 600 | `-0.006em` | 卡片标题、小节标题 |
| title | `--uiFontTitle` / `--uiLineTitle` | 16 / 24 | 600 | `-0.012em` | 对话框标题、分区小标题 |
| heading | `--uiFontHeading` / `--uiLineHeading` | 20 / 28 | 600 | `-0.018em` | 页面标题（`--uiFontDisplayFamily`） |
| display | `--uiFontDisplay` / `--uiLineDisplay` | 28 / 36 | 600 | `-0.028em` | 首页大标题（`--uiFontDisplayFamily`） |
| mono | `--uiFontMonoSize` / `--uiLineMono` | 12 / 18 | 400 | `0` | 代码、Diff、路径、哈希、小票 |

### 4.3 排版细则

- 所有字号 token 乘以 `--uiFontScale`（默认 1，设置中 85–125%），组件不写裸字号（D23）；字重只用 `400 / 500 / 600`。
- 标题默认 `text-wrap: balance`，长正文与对话说明默认 `text-wrap: pretty`；正文容器渐进启用 `text-autospace: normal`。
- 所有数字场景（编号、缩放、价格、耗时、表格、Token 计数）用 `tabular-nums`；哈希、密钥与代码行号追加 `slashed-zero`。

## 5. 间距与统一卡片间距规范

| Token | 值 | 典型用途 |
|---|---|---|
| `--uiSpace2` | 2 | 胶囊内按钮间距、分段控件内边距、**菜单/下拉/侧栏导览相邻行呼吸间距** |
| `--uiSpace4` | 4 | 胶囊内边距、卡片内嵌媒体内缩、菜单分割线上下外边距 |
| `--uiSpace6` | 6 | 菜单 / 下拉容器四边内边距、按钮内图文间距 |
| `--uiSpace8` | 8 | 菜单图文间距、独立胶囊之间、按钮组 |
| `--uiSpace10` | 10 | 移动端一级入口与紧凑胶囊左右内边距 |
| `--uiSpace12` | 12 | **同级卡片之间统一间距**、面板内边距、节点内容区、浮层与视口边缘、`dense` 卡片内边距 |
| `--uiSpace16` | 16 | **标题栏到下方卡片统一间距（无分隔细线）**、常规卡片四边内边距、表单项间距、菜单文字与尾部最小间距、Work 首页瀑布流大卡间距 |
| `--uiSpace20` | 20 | 对话框内边距（四边）、正文到底部按钮、画布点阵间距 |
| `--uiSpace24` | 24 | 设置页分区内边距 |
| `--uiSpace32` | 32 | 页面分区 |
| `--uiSpace40` / `48` / `64` | 40 / 48 / 64 | 首页大区块、欢迎页 |

以 4px 为主网格，6 与 10 为受控特例；菜单行左右内边距为组件级 token `--uiMenuItemPaddingX: 9px`（= 内缩 15 − 容器 6），仅用于菜单族的行、分组标题与分割线左右 margin。

**统一卡片与标题间距硬规则**：
- **标题栏 → 下方内容/卡片区**：统一 `16px`（`--uiSpace16`），**严禁在标题栏底部加细线分割**；
- **同级卡片之间**（圆桌席位、工作区卡片、Diff 与终端卡、对比卡）：统一 `12px`（`--uiSpace12`），仅 Work 首页大卡片瀑布流保持 `16px`；
- **卡片内部**：常规内边距 `16px`（`dense` `12px`），卡片内区块间距 `12px`。

## 6. 圆角与形制（全局卡片统一 12px，D3、D46）

| Token | 值 | 严格适用范围 |
|---|---|---|
| `--uiRadiusSm` | `8px` | 提示 tooltip、标签、缩略图、代码块、卡片内嵌媒体（`12 − 4` 同心）、`dense` 单行输入框 |
| `--uiRadiusControl` | `10px` | 桌面常规单行输入框、选择器触发器、数值步进器、表单搜索框（D46） |
| `--uiRadiusMd`（`--uiRadiusCard`） | **`12px`** | **全局所有卡片统一圆角**（画布节点、项目卡片、展示卡、圆桌席位卡、主持收束卡、Diff 卡、终端卡、对比卡、侧栏卡）、多行输入框、浮动面板、小地图、提示条、菜单行高亮（`18 − 6` 同心） |
| `--uiRadiusLg` | `18px` | 浮层容器：菜单、下拉、弹出层、对话框、工作窗、移动端底部弹层上沿 |
| `--uiRadiusFull` | `9999px` | 行动、导航与状态：所有按钮、图标按钮、独立悬浮工具条、一级入口胶囊、分段控件、双栏导览项、徽章、开关、Coda 底部独立大输入条 |
| 例外 | `4px` | 复选框（16×16） |

**全局卡片圆角红线**：严禁在任何卡片上混用 `10px`、`14px`、`16px` 或 `18px`——**凡是卡片一律 `12px`**。

**同心规则**：内边距小于外圆角时，内圆角 = 外圆角 − 内边距（菜单 `18 − 6 = 12`；卡片内嵌媒体 `12 − 4 = 8`；多行输入框内嵌标签 `12 − 4 = 8`）；内边距不小于外圆角时，内层用自身组件 token。不提供用户圆角滑杆（D3），禁止 `calc()` 派生新圆角值。现代 WebView 引擎渐进支持 `corner-shape: squircle`。

## 7. 阴影、光学棱线、双态材质与遮罩（D21、D43、D49）

### 7.1 阴影与光学棱线（浅 / 深双模式）

| 层级 | Token | 浅色 Light | 深色 Dark（Flexoki Black） | 用于 |
|---|---|---|---|---|
| e0 平面 | — | 无 | 无 | 停靠面板（面板之间 `1px borderDefault`） |
| 光学棱线 | `--uiSurfaceRim` | `inset 0 0.5px 0 rgba(255,255,255,0.72), inset 0 0 0 0.5px rgba(25,24,22,0.06)` | `inset 0 0.5px 0 rgba(255,252,240,0.09), inset 0 0 0 0.5px rgba(255,252,240,0.05)` | 叠加于 eNode / e1 / e2 / e3 与玻璃层，建立顶光物理轮廓（D43） |
| eNode | `--uiShadowNode` | `0 1px 2px rgba(25,24,22,.03), 0 3px 10px rgba(25,24,22,.03)` | `0 1px 3px rgba(0,0,0,.32), 0 4px 12px rgba(0,0,0,.22)` | 节点卡片、内容卡片、聚焦抬起输入框 |
| e1 浮动 | `--uiShadowFloat` | `0 1px 3px rgba(25,24,22,.04), 0 4px 12px rgba(25,24,22,.035)` | `0 2px 6px rgba(0,0,0,.36), 0 6px 16px rgba(0,0,0,.26)` | 画布独立胶囊、一级入口、悬浮按钮、小地图、浮动 Agent、选区工具条 |
| e2 菜单 | `--uiShadowMenu` | `0 2px 8px rgba(25,24,22,.05), 0 10px 24px rgba(25,24,22,.06)` | `0 4px 14px rgba(0,0,0,.44), 0 14px 30px rgba(0,0,0,.34)` | 菜单、下拉、弹出层、高一级收束卡 |
| e3 对话框 | `--uiShadowDialog` | `0 6px 20px rgba(25,24,22,.08), 0 18px 40px rgba(25,24,22,.08)` | `0 10px 28px rgba(0,0,0,.52), 0 24px 52px rgba(0,0,0,.42)` | 对话框、工作窗、抽屉 |
| 感知淡色 | `--uiCardTintMix` / `--uiFolderTintMix` | `14%` / `9%` | `7%` / `5%` | Coda 卡牌与分组牌淡色：统一改用 `color-mix(in oklch, <头像色> var(--uiCardTintMix), var(--uiBgElevated))` |

### 7.2 双态材质协议（实色底座 vs macOS `macGlass`，D49）

| 材质角色 | 常规实色底座（Win / Linux / Android / Web） | macOS 液态玻璃（`html.macGlass` + `macChrome.rs`） | 使用约束 |
|---|---|---|---|
| `--uiBgApp` | 浅 `#F7F6F4` / 深 `#100F0F` | `transparent`（透出原生 `NSGlassEffectView` + 浅 72% / 深 76% 原生色膜） | 主题圆形切换期间短暂切回实色保证边界清晰 |
| `--uiMaterialGlass` | 浅 `rgba(255,255,255,0.84)` / 深 `rgba(28,27,26,0.82)` + `blur(20px) saturate(180%)` | 浅 `rgba(255,255,255,0.74)` / 深 `rgba(28,27,26,0.78)` + 同上 + `--uiSurfaceRim` | **仅用于控制浮岛**（模式开关、悬浮按钮、画布胶囊、Coda 输入条），每屏主视口 ≤ 4 块 |
| `--uiGlassMenu` | `var(--uiBgElevated)`（实色） | 浅 `rgba(255,255,255,0.92)` / 深 `rgba(40,39,38,0.92)` + `blur(24px) saturate(160%)` + `--uiSurfaceRim` | 菜单、弹出层、轻量确认框；92% 不透明度保障清晰度 |
| 重阅读窗口 | `var(--uiBgElevated)` | **保持实色 `var(--uiBgElevated)`** + `--uiSurfaceRim` | 设置中心、科研文献、代码 Diff、长文编辑绝不透底模糊 |
| `--uiScrim` / `Strong` | 浅 `rgba(15,15,18,0.36)` / `0.72` | 深 `rgba(0,0,0,0.58)` / `0.82`（灯箱 `Strong` 叠 `blur(12px)`） | 遮罩层 |

`html.macLiveResizing`（窗口边缘实时缩放期间）暂停 `backdrop-filter`；不支持 `backdrop-filter`、`prefers-reduced-transparency: reduce` 或低端移动设备回退为对应实色 token。

## 8. 层级 z-index

| Token | 值 | 内容 |
|---|---|---|
| 组件内部 | 0 / 1 / 2 | 组件根元素加 `isolation: isolate`，内部只用这三个值 |
| `--uiZCanvasOverlay` | 10 | 选区框、对齐线、选区工具条 |
| `--uiZCanvasControls` | 20 | 画布独立胶囊、小地图 |
| `--uiZFloatingPanel` | 30 | 浮动 Agent、任务日志面板 |
| `--uiZSticky` | 40 | 吸顶头部、设置小节吸顶条 |
| `--uiZDrag` | 50 | 拖拽预览 |
| `--uiZModeLayer` | 1000 | 主模式层容器 |
| `--uiZModeSwitch` | 1001 | 左侧垂直居中竖向一级入口胶囊与全局悬浮按钮 |
| `--uiZModeOverlay` | 1500 | Work 内嵌 Harness 覆盖层、设置引导遮罩层 |
| 托管弹层基底 | 2000 | `modalDialog` / 遗留 Element Plus 弹窗基底（`ElConfigProvider zIndex=2000`） |
| `--uiZPopover` | 2050 | 压过对话框的弹出层与下拉选择器（D24） |
| `--uiZNotification` | 2100 | 通知、Toast、报错与昨日用量胶囊（D24） |
| `--uiZWindowControls` | 2200 | Windows 融合标题栏窗口控制按钮与上沿缩放热区 |
| `--uiZTransitionMask` | 3000 | 模式切换与全屏展开遮罩 |

组件代码不得手写 100 以上的裸值，一律引用上述 token。

## 9. 动效与物理交互

### 9.1 常规过渡 token

| Token | 值 | 用于 |
|---|---|---|
| `--uiDurationInstant` | 80ms | 按下、开关切换 |
| `--uiDurationFast` | 140ms | 悬停、底板变化、退出淡出 |
| `--uiDurationBase` | 200ms | 菜单/弹出层进入、输入框聚焦抬起 |
| `--uiDurationSlow` | 280ms | 对话框、面板、底部弹层、消息次要元素淡入 |
| `--uiDurationFold` | 380ms | Coda 卡牌栏分组展开与收起（双方向同速） |
| `--uiDurationShimmer` / `--uiDurationPulse` | `1.8s` / `1.6s` | 循环态扫光与 AI 思考微脉冲专用 token |
| `--uiEaseStandard` | `cubic-bezier(0.2, 0, 0, 1)` | 通用状态变化 |
| `--uiEaseEnter` | `cubic-bezier(0, 0, 0, 1)` | 进入 |
| `--uiEaseExit` | `cubic-bezier(0.3, 0, 1, 1)` | 退出（约进入的 0.7 倍时长） |
| `--uiEaseOutExpo` | `cubic-bezier(0.16, 1, 0.3, 1)` | 不回弹的整体顶起、滑入、展开与淡入 |
| `--uiEaseInOut` | `cubic-bezier(0.65, 0, 0.35, 1)` | 对称缓入缓出，用于分组收起与组内补位 |

### 9.2 基本规则

- 菜单和弹出层：`opacity 0→1`，`scale 0.97→1`，`transform-origin` 指向触发器；退出只淡出（Fast）。
- 只动 `transform` 与 `opacity`，底板过渡用 `background-color` 140ms。例外：设置中心内容高度变化用 Slow + OutExpo，小节折叠用 `grid-template-rows` `0fr ↔ 1fr` 同曲线。节点卡片不做阴影、尺寸或 filter 动画。

### 9.3 三档真实物理弹簧（CSS `linear()`，D47）

以二阶阻尼弹簧数值采样生成的 CSS `linear()` 取代旧版单一 10% 过冲贝塞尔；在 `@supports (animation-timing-function: linear(0, 1))` 下启用，不支持时自动回退 `--uiEaseOutExpo`：

| 档位 | 时长 / 阻尼 | CSS `linear()` 曲线 | 用于 |
|---|---|---|---|
| `--uiSpringSnappy` | `320ms`（`ζ=0.768`，过冲 2.27%） | `linear(0, 0.0862, 0.2689, 0.4704, 0.6501, 0.7914, 0.8923, 0.958, 0.9965, 1.0157, 1.0227, 1.0226, 1.019, 1.0144, 1.0099, 1.0062, 1)` | 一级入口滑动胶囊、分段滑块、开关、悬浮按钮、工具条弹入 |
| `--uiSpringGentle` | `460ms`（`ζ=0.895`，过冲 0.18%） | `linear(0, 0.0923, 0.2761, 0.4679, 0.6321, 0.7586, 0.8493, 0.9107, 0.9503, 0.9745, 0.9885, 0.9961, 0.9999, 1.0014, 1.0018, 1.0017, 1)` | 对话消息到达、工作窗/抽屉滑入、Work 项目卡上浮、Coda 实体位移 |
| `--uiSpringPlayful` | `500ms`（`ζ=0.699`，过冲 4.63%） | `linear(0, 0.0973, 0.3033, 0.5277, 0.7221, 0.8677, 0.9634, 1.0176, 1.0416, 1.0463, 1.0406, 1.0307, 1.0204, 1.0117, 1.0053, 1.0012, 0.9989, 0.998, 1)` | 仅限拟物时刻：小票撕下 FLIP 居中、Coda 卡牌开合、报错通知弹入 |

- 弹簧只作用于 `transform`；`opacity` 始终走 `--uiEaseOutExpo`（Base / Slow）。
- 编排错峰每项间隔 `32–40ms`，最多错峰 10 项；主体后 160ms 内淡入次要元素；错误提示可短促横向抖动（约 420ms，`--uiEaseOutExpo`），不循环。

### 9.4 AI 原生状态动效

- **思考中（Thinking）**：废弃三个 5px 跳动圆点，统一改用 **`6px` 油墨红呼吸微脉冲点（核心缩放 + 柔和淡光环，`--uiDurationPulse`）+ 柔和文字扫光（`--uiDurationShimmer`）**。
- **流式正文揭示**：最新到达的 Markdown 块采用 `120ms` 渐显过渡，不引起整段重排闪烁；停止生成立即定格。
- **工具链与圆桌推演**：运行态扫光，完成后以 `Snappy` 收束为单行摘要并附 `tabular-nums` 耗时。

### 9.5 View Transitions 与模式切换

- **主题切换**：使用 `document.startViewTransition()` 配合柔和模糊与渐显过渡（`--uiDurationSlow` + `--uiEaseStandard`，`macGlass` 下 `html.themeTransitioning` 短暂承接实色底板）。
- **一级入口切换**：从触发按钮中心以 `clip-path: circle()` 揭开并错峰浮起 `data-rise` 元素；`macGlass` 下采用互补 `radial-gradient` 镂空保持全程通透。JS 动画统一读取 §9 token，不另写裸时长与裸曲线。

### 9.6 减弱动效

`prefers-reduced-motion: reduce` 时所有 `--uiDuration*`（含循环态）置 `0ms` 或静态，取消位移、缩放、弹簧与圆形揭开；JS 动画经 `reducedMotion()` 判断直接跳转终态。

## 10. 图标红线与四大产品品牌 Mark（D52）

### 10.1 全局禁止 Emoji 与 Tabler 线性图标

- **全局禁止 Emoji 红线**：所有按钮、菜单、卡片、徽章、提示条与空状态**严禁使用任何系统 Emoji 或杂乱 Unicode 图标**，统一使用 Tabler（`@tabler/icons-vue`）单色线性 SVG，颜色继承 `currentColor`（菜单默认 `textSecondary`，危险项 `dangerIcon`，按钮随文字）。图标按钮必须提供 `aria-label`；RTL 下镜像方向箭头、chevron、撤销/重做、返回与侧栏展开，媒体与品牌图标不镜像。

| 尺寸 | 描边 | 用于 |
|---|---|---|
| 14 | 1.75 | 菜单尾部 chevron / 对勾、`compact 24` 与 `sm 28` 按钮、12px 文字同行 |
| 16 | 1.75 | 默认：`md 32` 按钮、菜单行、节点标题栏 |
| 18 | 1.75 | 画布独立胶囊图标按钮、`lg 40` 按钮 |
| 20 | 1.75 | 悬浮按钮、移动端工具条 |
| 40 / 48 | 1.25 | 空状态插图 |

### 10.2 四大产品品牌 Mark（双模式自适应，D52）

| 产品 | 图标形态 | 构造说明 |
|---|---|---|
| **Coda Bot** (`bot`) | **现有二次元圆形头像** | 复用 `apps/desktop/web/src/assets/codaAvatar.svg`（圆形裁切 `scale(1.4)`、`transform-origin: 38% 100%`、`--uiOnNodeSolid` 倾角 8° 双眼眨眼/张望，外圈 `1px --uiBorderDefault` 保障双主题轮廓清晰）；品牌线稿形象沿用 `logoMark.svg` |
| **Coda for Work** (`work`) | **重绘 `workMark`（节点工作流）** | 移除与 Harness 混淆的旧 `>` 终端符。圆角方块（`rx="6.5"`，`--uiTextPrimary` 实底），内嵌左上/右下双模块化画布节点块与贝塞尔流线弧（`--uiBgCanvas` 镂空），左下角以一枚 **油墨红 `--uiBrand` 源节点圆点**水平接入输出节点 |
| **Coda Harness** (`harness`) | **新增 `harnessMark`** | 同规格圆角方块（`rx="6.5"`，`--uiTextPrimary` 实底），内嵌双斜杠代码核 `//`（`--uiBgCanvas` 镂空）与右下 **油墨红 `--uiBrand` 执行光标块** |
| **Coda for Science** (`science`) | **新增 `scienceMark`** | 同规格圆角方块（`rx="6.5"`，`--uiTextPrimary` 实底），内嵌三顶点对称棱镜轨道（`--uiBgCanvas` 镂空）与中心 **油墨红 `--uiBrand` 实证核心** |

## 11. 组件与产品界面规范

### 11.1 按钮与图标按钮（对齐自有 `actionButton`，D44）

| 属性 | compact 24 | sm 28（`dense` 默认） | md 32（常规默认） | lg 40 |
|---|---|---|---|---|
| 高度 / 圆角 | 24 / `full` | 28 / `full` | 32 / `full` | 40 / `full` |
| 左右内边距 | 10 | 12 | 14 | 18 |
| 字号 / 字重 | 12 / 500 | 12 / 500 | 13 / 500 | 14 / 500 |
| 图标 / 间距 | 14 / 4 | 14 / 6 | 16 / 6 | 18 / 8 |
| 图标按钮 | 24×24（图标 14） | 28×28（图标 16） | 32×32（图标 16） | 40×40（图标 18） |

| 变体 | 默认 | 悬停 | 按下 / 键盘焦点（无外环） | 使用场景 |
|---|---|---|---|---|
| **ink**（常规主，D44） | `inkFill` + `textOnInk` | `inkFillHover` | `inkFillPressed`（按下 + `scale 0.97`） | 保存、确认、继续、新建、发送等高频常规主操作 |
| **brand**（点火主） | `brandFill` + `#FFFFFF` + `brandRim` | `brandFillHover` | `brandFillPressed`（按下 + `scale 0.97`） | 运行/生成、官网下载、首次启用模块等区域唯一点火动作 |
| **secondary** | `fillDefault` + `textPrimary` | `fillStrong` | 按下 `fillStrong + scale 0.97`；焦点 `brandTintStrong` | 次要操作 |
| **ghost** | 透明 + `textSecondary` | `fillSubtle` + `textPrimary` | 按下 `fillDefault + scale 0.97`；焦点 `brandTintStrong` | 工具栏、行尾操作、辅助入口 |
| **danger** | `dangerTint` + `dangerText` + `dangerIcon` | `dangerTintHover` | `dangerTintHover`（按下 + `scale 0.97`） | 破坏性操作，必带 Tabler 图标、永不实心 |
| **link** | `brandText` | 加下划线 | — | 文内跳转 |

所有按钮均为胶囊、无 `border` / `outline`。移动端按钮点击区域 `≥ 44×44`（紧凑按钮经 `::before` 扩展热区）；禁用态 `opacity: 0.4; cursor: not-allowed`。

### 11.2 独立式工具条与一级入口胶囊

- **画布独立胶囊**：高 `40`、内边距 `4`、圆角 `full`、材质 `--uiMaterialGlass`、阴影 `--uiSurfaceRim, --uiShadowFloat`、胶囊间间距 `8`、每块最多 5 个 32px ghost 图标按钮（图标 18），当前工具用 `fillStrong`；核心单一操作可为独立 40px 圆形点火按钮。画布布局：左上工作区菜单、底部居中工具、左下缩放（− 100% +，数字最小宽 48）、右下小地图；选区工具条悬浮于包围盒上方 `12px`。
- **左侧垂直居中竖向悬浮一级入口胶囊（`modeSwitch`，D56）**：固定悬浮在视口左侧垂直居中（`left: max(var(--uiSpace16), env(safe-area-inset-left))`、`top: 50%; transform: translateY(-50%)`、`z-index: var(--uiZModeSwitch)`），竖向单列圆角 `full` 玻璃胶囊（宽 `44px`、内边距 `4`、项间 `gap: 2px`，材质 `--uiMaterialGlass` + `--uiSurfaceRim, --uiShadowFloat`）；顺序自上而下固定 `Coda → Work → Harness → Science`（按可用模块显示），统一使用 §10.2 四大产品 Mark（每项 `36×36` 圆形按钮，悬停或键盘焦点在右侧浮现模块名称与快捷键提示；触控/窄屏下扩大点击热区至 `≥ 44×44`）；选中态采用沿 Y 轴平滑位移的 `fillStrong` 共享滑动胶囊（`--uiSpringSnappy`，减弱动效下直接切换）；组件在 `:root` 维护 `--modeSwitchRailOffset`（无可用模块或独立 App 时为 `0px`）。各家族产品（Work / Harness / Science）保持全幅铺满视口，不在左侧额外切出整条占位竖条或底板，由悬浮胶囊与左下角用户按钮浮于内容之上，仅在各页面内容区按 `--modeSwitchRailOffset` 避让可交互元素。

### 11.3 浮动菜单、下拉、对话框与双栏工作窗（参照 P2、D26、D53）

| 组件 | 规格 |
|---|---|
| 菜单 / 下拉容器 | `--uiGlassMenu` + `--uiSurfaceRim, --uiShadowMenu`，无描边，圆角 `lg 18`，内边距 `6`（四边），**纵向 Flex 且 `gap: 2px`（`--uiSpace2`）**；宽 180–320（常用 200–240）；距触发器 `6`，距视口 `≥ 12` |
| 菜单行与防粘连规范 | 高 `34`，左右内边距 `--uiMenuItemPaddingX (9)`，高亮圆角同心 `md 12`（`18 − 6`），内容距容器四边恒为 `15`；结构 `[Tabler 图标 15–16][8][文字 13/20 单行省略][≥ 16][尾部]`；**相邻行之间固定保留 `2px` 间隙**，避免选中态与相邻悬停态圆角底板贴边咬合；**菜单行本体严禁加外投影** |
| 行状态与单激活互斥 | **同一菜单/下拉容器内，鼠标悬停与键盘焦点共享唯一激活项（互斥），同一时刻至多一行呈现 `fillDefault` 高亮**；当前选中项 `fillSubtle` + 尾部对勾；危险项激活 `dangerTint` + `dangerIcon`；禁用 `textDisabled` 无悬停；尾部快捷键 `12/16 textTertiary`（激活行内提亮至 `textSecondary`），子菜单 chevron 14 |
| 分割线与分组标题 | 分割线 `1px borderSubtle`，`margin: 4px 9px`（叠加两侧 `2px` 列表 `gap`，实际净距仍精确保持 `6 · 1 · 6`，左右内缩 `15` 对齐图标）；分组标题高 `28`，内边距 `9`，`11/16 textTertiary` |
| 子菜单 / 下拉面板 / 键盘 | 子菜单水平重叠 `-6`、悬停 `120ms` 展开；下拉最大高 `320` 内部滚动；方向键移动、Enter 执行、Esc 逐级关闭、首字母跳转 |
| 轻量对话框与确认框（保留竖卡，D26） | 宽 `300–360`，`bgElevated` + `--uiSurfaceRim, --uiShadowDialog`，圆角 `lg 18`，四边内边距 `20`，最高 `85vh`；顶部居中 `48` 圆形徽章（图标 24，按语义用对应 Tint + Icon）+ 居中标题 `16/24 600` + 标题到正文 `12` + 正文到按钮 `20`；按钮竖排全宽高 `40`，主操作在上（普通确认 `ink`、危险确认淡底 `danger`、核心启用 `brand`） |
| 中等表单 / 编辑 / 详情工作弹窗（`.workDialog`） | 宽 `420–640`（设置子弹窗、供应商编辑、MCP 编辑、插件详情/配置、技能/Agent 编辑器、系统提示词、记忆编辑、例行任务等），`bgElevated` + `--uiSurfaceRim, --uiShadowDialog`，圆角 `lg 18`，四边内边距 `20`，最高 `85vh`；顶部左对齐紧凑头（可选 `28×28` 语义圆形徽章 + 标题 `16/24 600` + 可选副标题，右上 `28px` 关闭钮，头部与正文无分隔线、留白 `16px`）；正文独立滚动；桌面底栏横排右对齐 `32px` 按钮（可经 `.workDialogFooterStart` 左置导出/卸载/测试连接/恢复默认等辅助或危险操作） |
| 复杂工作窗（桌面双栏，D53） | 设置中心、协作空间设置、素材库、Zotero/信源导入、全文检索等高信息密度窗口，桌面采用 `720–860px`（`min(860px, 100vw - 48px)`）× `min(640px, 85vh)` 非对称双栏：左 `188px` 轻底导览（`fillSubtle` + 右隔 `1px borderSubtle`，导览行高 `34`、圆角 `full`、行间 `gap: 2px`，**选中态只切换 `fillDefault` 底板 + `textPrimary 600`，左侧严禁加竖条**），右 `bgElevated` 独立滚动 |
| 宽幅例外 | 浏览器面板、3D 场景编辑器、全景查看器、全屏预览与全屏编辑保留 `wideDialog` / `fullscreen` |
| 移动端（≤ 640px，D13、D27） | 菜单行高 `44`（左右内边距 `9`，行间 `2px`）；所有对话框与工作窗转为底部弹层（全宽、上沿圆角 `18`、顶部 `4×36` 拖拽条、适配 `env(safe-area-inset-bottom)`），双栏导览折回顶部横向胶囊切换 |

### 11.4 输入、表单控件与面板（D8、D46）

| 组件 | 规格 |
|---|---|
| 单行输入框 / 选择器触发器 | 高 `28 (dense)` / `32 (默认)` / `40 (大)`，**圆角 `--uiRadiusControl (10px)`**（`dense` 用 `sm 8px`），左右内边距 `12`，无描边。默认 `fillDefault`；悬停 `fillStrong`；聚焦抬起 `--uiInputFocusBg` + `--uiInputFocusShadow`（浅色 `bgElevated + surfaceRim + shadowNode`，深色 `#3C3B38` + 增强受光棱线 + `shadowNode`，无外环）+ `--uiBrand` 光标；错误态 `dangerTint` + 下方 `12/16 dangerText` 说明与 Tabler 图标（始终带可见标签或占位符） |
| 多行输入框 | 圆角 `md 12`，内边距 `8 12`，最小高 `64`，状态同上 |
| 开关 / 复选框 / 单选 / 滑块 | 开关开启轨道 `--uiBrand` + 白滑块，关闭 `fillStrong` + `1.5px borderControl`；复选框 `16×16` 圆角 `4`、选中 `--uiBrand` 实心 + 白对勾；滑块轨高 `4` 填 `--uiBrand`，滑块 `16` 圆形白底 + e1 |
| 停靠面板 | `bgSurface`，面板间 `1px borderDefault`，无阴影；面板头高 `40`（`dense 36`），标题 `13/20 600` |
| 浮动面板 | `bgElevated`，圆角 `md 12`，阴影 `--uiSurfaceRim, --uiShadowFloat`，距视口 `12` |
| 分段控件（≤ 5 项） | 高 `32`（`dense 28`），`fillDefault` 底，内边距 `2`，圆角 `full`，选中滑块走 `--uiSpringSnappy`（浅 `bgElevated + e1`，深 `fillStrong + surfaceRim`） |
| 下划线标签页 / 停靠标签 | 下划线标签高 `36`、`13/500`，激活 `textPrimary` + `2px --uiBrand` 圆头短条；停靠标签高 `32`，关闭图标 14 仅悬停与激活显示 |

### 11.5 画布节点卡片与连线

| 部位 | 规格 |
|---|---|
| 卡片 | 默认宽 `224`，最小宽 `160`；`bgNode`，无描边，统一圆角 `md 12`，阴影 `--uiSurfaceRim, --uiShadowNode` |
| 标题栏 | 高 `36`，左右内边距 `10 / 8`，`[编号徽章][8][Tabler 类型图标 16 textSecondary][标题 13/20 500 单行省略][24 ghost 操作按钮]`（悬停显示，触控常驻） |
| 内容区 | 内边距 `4 12 12`，字号 `13/20`；内部控件用 `28` 尺寸；内嵌媒体内缩 `4`、圆角同心 `sm 8` |
| 状态 | 悬停只显操作钮；选中换 `--uiNodeSelected` + 实底徽章；**运行中在内容区顶部内缩 `3px` 圆角胶囊进度槽（严禁贴卡片顶沿细线）**；错误换 `dangerIcon` 与 `dangerText`；禁用内容区不透明度 `0.5` |
| 远景降级 / 画布底 / 框选 | 缩放 `< 0.4` 只渲染徽章与标题；画布底 `bgCanvas` 叠 `1px` `--uiCanvasDot` 点阵（间距 `20`）；框选填 `--uiBrand` 6% + `1px --uiBrand` 选区边 |

### 11.6 Coda 对话界面

Coda 是 Coda Bot 本体，在严格遵守本规范色彩、统一 `12px` 卡片圆角、零 Emoji 与双模式约束的前提下保留实体陪伴温度（实现位于 `apps/desktop/web/src/components/bot/` 与 `components/agent/conversation/`）：

- **页面结构**：对话区宽 `min(100%, 820px)` 居中、正文 `14/22`；底部卡牌栏左右 `mask-image` 渐隐、卡牌 `76×96`（`≤ 760px` 为 `62×80`）圆角统一 `md 12`、`bgElevated + surfaceRim + eNode`、头像 `40`（窄屏 `32`）、分组牌 135° / 展开 90° 渐变改为 `oklch` 混色、展开用 `OutExpo` / 收起用 `InOut`（`--uiDurationFold`）。
- **悬浮按钮（用户菜单、版本更新，D25 保留）**：左下角 `44` 圆形（用户菜单固定距底 `16`，有更新时在其上方显示 `--uiBrand` 云下载图标按钮），`--uiMaterialGlass` + `--uiSurfaceRim, --uiShadowFloat`，图标 `20`，距视口 `16` 并适配安全区；**悬停保持 `fillDefault + scale(1.08)`，按下 `scale(0.94)`**；一级入口胶囊独立位于左侧垂直居中（§11.2、D56）。
- **报错通知、昨日用量胶囊、打印口与小票（D38–D39）**：沿用 v1.2 完整交互与尺寸——右上角独立玻璃胶囊（`--uiZNotification`）；小票宽 `320` 固定白纸 `.uiPaperSurface`、`mono 12/16`、`tabular-nums`、四段 `OutExpo` 出纸 + Web Audio 现场合成走纸/撕纸音效、撕下 `--uiSpringPlayful` FLIP 居中 + 分享图（含线稿圆形 `logoMark` 与字符画底纹）；反馈弹窗提交缩卡并滑出。
- **消息与输入区**：主人消息右对齐 `fillDefault` 圆角 `md 12`、Coda 回复左对齐 `fillSubtle` 圆角 `md 12`（多段回复按语义分段拆分为多条连续气泡逐句弹出，同轮气泡间距 `8px`，群聊配左侧 28 头像且首泡显示成员名）；代码块禁 sticky 工具栏；输入框上方左侧状态进度行（`botProgress.vue` + `pixelStatusIcon.vue`）左右分别与输入框行内最靠边控件对齐，使用 5 组 5×5 像素矩阵状态动画（思考 / 搜索 / 编写 / 运行 / 询问，浅深色双套 5 阶色板）+ 左向右扫光状态短语且不露出思考链内容，其他对话流的思考态沿用 §9.4 油墨红呼吸微脉冲；主动停止显示 `role="status"`「已停止生成」；工具调用行居中 `full` 胶囊，详情块 `fillSubtle` 圆角 `md 12`；内嵌授权/规划/打开 Work 卡统一 `md 12`（每卡最多一主钮）。底部独立输入条 `fillDefault`（`macGlass` 下通透玻璃 + `--uiSurfaceRim`），圆角 `lg 18`，单行高 `48`、最高 `50vh`，发送按钮常规用 **`ink` 圆形主按钮**，语音输入整条换 `brandTint`；实色模式下输入区不透明盖住消息流，`macGlass` 下消息列表底部 `18px` `mask-image` 渐隐。
- **状态例外（D25）**：卡牌悬停上浮 6 展开牌背、当前会话上浮 14 + e1 + 底部 16×4 `--uiBrand` 指示条；多选/拖放目标用 `2px --uiBrand` 选区环；头像沿用 `codaAvatar.svg` 与 10 款内置形象（圆形裁切 + 眨眼张望）。

### 11.7 设置面板版式

在 §11.3 双栏工作窗右侧内容区延续「两层为止、不叠卡中卡」版式，共用类 `.settingSubTitle`、`.settingBlock`、`.settingRow`（`.clickable`）、`.settingRowText`、`.settingRowTitle`、`.settingRowDesc`、`.settingRowControl`、`.settingTag` 由全局样式提供：
- 左侧导览按三组区分主次：顶部主区（通用 / 账号 / 模型供应商 / 个性化）、中部弱标题「能力与扩展」（模块 / 插件与 MCP / 设备与工具）、底部沉底「关于」；
- 右侧不重复展示左侧菜单大标题：多子项分类直接在顶栏左侧放置极简下划线 Tab（高 `36px`，激活项底部 `2px --uiBrand` 指示条与顶栏底线平齐），单页分类顶栏仅保留右上角关闭按钮，不再使用自动折叠小节；
- 设置行（`.settingRow`）与块级设置项（`.settingBlock`）最小高 `48`、上下 `12`、相邻项之间一律以 `1px borderSubtle` 细线分隔，模块与自定义供应商列表同步采用细线行列表而非再叠底板卡片；控件统一 `32` 默认尺寸；
- **账号页 Token 活跃度热力图**（`panels/tokenUsageActivity.vue`）：仅在「设置 → 账号」展示（桌面双栏与移动端子页，不挂入紧凑登录弹窗），`md 12` 圆角暖炭黑底板配 Ember 5 阶渐亮方块矩阵（53 周 × 7 天，周一/周三/周五纵轴与月份横轴、右下「少—多」图例及单实例悬浮详情卡），严格以 Token 消耗量越高越明亮映射（共享/接力远端无权限时静默隐藏）。

### 11.8 Work 首页与协作空间（`/work`、`/workspace`）

实现位于 `packages/workbench/src/home/` 与 `packages/workbench/src/collab/`：
- **Work 首页（`/work`）**：沿用 v1.2 四角悬浮按钮（`.floatButton` 保留 `scale(1.08)`）、内置固定参数字符潮汐（D40）、零项目雕塑居中创建条（使用重绘后的 `workMark`）与瀑布流「排列」/ 指针跟随「幻灯片」双视图（D32–D35）；顶部玻璃切换胶囊（画布工程 / 协作空间）统一采用 `--uiSurfaceRim, --uiShadowFloat`；画布项目卡片与协作空间卡片均采用 `bgNode`、统一圆角 `md 12`、`--uiSurfaceRim, --uiShadowNode`、间距 `16`、悬停上浮 `6` 走 `--uiSpringGentle`；协作空间轨道顶栏收敛为刷新图标钮 + `ink`「新建 / 接入」+ `brand`「AI 引导部署」三动作，空间删除钮悬停/聚焦显现（触控常驻）。
- **协作空间（`/workspace`）**：整屏统一继承根部 `--uiBgApp`（与 Bot / Science 一致，`macGlass` 下通透衔接左侧专用切换轨）；左侧导航采用 `md 12` 圆角 `bgSurface` 悬浮停靠面板卡（默认 `248px`，支持 `208–360px` 隐形 `12px` 列宽拖拽手柄与折叠展开，无生硬竖线与底部横线，导览行 `34px`、`gap: 2px`、纯底板高亮、零噪音 `0` 徽章；`≤ 960px` 退化为侧滑抽屉）；右侧主区取消独立空行工具栏，由各模块页唯一单行顶栏右侧统一承接 `Work Agent` 与侧栏展开按钮；全模块淘汰原生 `<select>`（改用 `dropdownMenu` 胶囊/软矩形触发器与分段控件），TODO 看板采用三列自适应均分（零横向滚动条）与列内就地快速连录，在线文档与调研报告正文采用居中限宽 `780px` + `--uiFontProse` 排版，运维知识库采用可折叠高级筛选与 `--uiDiff*` 审稿 Diff，双栏空间设置与冲突弹窗内嵌区使用 `fillSubtle` 避免 `bgElevated` 深色层级倒挂。

### 11.9 官网

实现位于 `apps/site/`（`codabot.app`），沿用 v1.2 §11.9 全部布局规则（D36–D37：展示字号 `--uiFontHero` / `--uiFontSection`、首屏下载主线与字符潮汐线稿、交流群固定白底二维码），颜色、字体（`Google Sans + MiSans`）与深色（Flexoki Black）经 `@coda/tokens` 与客户端完全对齐，大标题句号用 `--uiBrand`，下载与运行按钮独占 `--uiBrandFill`。

### 11.10 设置引导

实现位于 `apps/desktop/shell/src/macSplash.rs` 与 `apps/desktop/web/src/components/setupGuide/`，全程保持居于**真实路由页面之上**的**八步同级原生毛玻璃悬浮弹窗**形态（禁用伪造底面、多余细线与无意义圆球/泡泡装饰，全部控件与导航统一 `-webkit-user-select: none; user-select: none`）：
- **原生毛玻璃窗体框架（`.guideWindow`）**：使用 `--uiMaterialGlass` 配合 `backdrop-filter: blur(28px) saturate(180%)` 与 `--uiSurfaceRim, --uiShadowDialog`，与 `.modeSwitch` 保持一致的半透模糊质感；窗顶与窗底不加多余分隔细线，仅以克制留白区分层次——窗顶仅置简洁英文眉题与右侧「跳过引导」（末页隐藏），**不放多余数字序号**；窗底集成「返回」、8 步交互圆点与 `--uiInkFill` 主按钮「继续 / 进入 Coda」（符合 D44）；
- **逐页聚光灯高光 + 真实只读示例内容（`?guidePreview=1`）**：
  - **01 欢迎与模块装配（`wideSplit`，`880px`）**：叠在真实 `/coda` 上，聚光灯高光框选左上角 `.modeSwitch` 一级入口胶囊，支持对 Work / Harness / Science 执行下载、删除与开启/关闭；
  - **02 Coda Bot（`splitRight`，`780px`）**：叠在真实 `/coda` 上，聚光灯高光框选底部 `.botDock .dockTrack` 多卡栏；
  - **03 画布工作台（`splitLeft`，`780px`）**：叠在真实工程内画布页面 `/workbench?guidePreview=1` 上（空数据时呈现真实顶栏、底栏工具条与四节点连线只读画布示例，绝不落盘），聚光灯框选 `.workspacePage .panelSwitcher`；
  - **04 协作空间（`splitRight`，`780px`）**：作为独立同级步骤叠在真实空间内看板工作区 `/workspace?guidePreview=1` 上（空数据时呈现左侧导航栏 + 三列 TODO 看板只读示例），聚光灯框选 `.collabRoot .todoBoardView .moduleHeader`；
  - **05 Coda Harness（`splitLeft`，`780px`）**：叠在真实 `/harness?guidePreview=1` 上（空数据时呈现三栏只读预览：左栏示例工程与历史会话、中栏执行时间线/Diff/终端、右栏 Git 变更 Diff），聚光灯框选 `.projectSelect`；
  - **06 Coda for Science（`editorial`，`800px`）**：叠在真实科研三栏工作区 `/science?guidePreview=1`（`scienceWorkspace`：左文献与知识脉络栏 + 中圆桌研讨流 + 右共识结论卡 Markdown 检视），聚光灯框选 `.scienceWorkspace .stageTopBar`；
  - **07 电脑权限（`compact`，`820px`）**：切回真实 `/coda`，聚光灯框选输入栏 `.permissionButton` 盾牌按钮，上方双栏毛玻璃浮窗内左栏呈现 `reviewToolCall()` 网关与高危拦截说明，右栏呈现三档权限单选；
  - **08 登录与社区收尾（`finale`，`740px`）**：叠在真实 `/coda` 上，半透双列卡片呈现账号登录与自有离线供应商入口，下方置 GitHub 点 Star（`ZASENJC/codabot`）与 QQ 交流群（二维码 Popover + 直接加群链接），外链点击兼容 Tauri 外部浏览器与普通浏览器弹窗回退。

### 11.11 Coda Harness 界面规范（D50，双模式）

面向专业开发者与 Vibe Coding 用户的编程 Agent 界面（`packages/harness/`），追求高信噪比与精密代码工坊气质：

| 部位 | 规格 |
|---|---|
| 密度档与间距 | 页面根启用 `data-density="dense"`（控件 `28px`、输入圆角 `sm 8px`、顶栏高 `44px`）。**标题栏与下方内容/卡片之间不加分隔细线，统一留白 `16px`；同级卡片间距 `12px`；所有卡片圆角统一 `12px`** |
| 三栏编程工作区与空态 | 整屏继承 `--uiBgApp`（`macGlass` 下直接透出原生液态玻璃，Work 嵌入覆盖层保留 `--uiBgAppNested`），内容按 `--modeSwitchRailOffset` 避让；空态居中展示 `harnessMark (48px)` + 定位短句 + `ink` 主按钮「打开项目文件夹」+ 最近工程单列快捷行（高 `36`、等宽缩短路径）。打开工程后呈现对齐 Science 的三栏悬浮停靠工作台：<br>• **左栏（工程与会话，默认 `248px`，可拖拽 `200–400px`）**：`md 12` `bgSurface` 悬浮卡（叠 `--uiSurfaceRim, --uiShadowNode`），承载返回/品牌头、搜索筛选、新建对话、多工程分组（活跃工程置顶展开历史会话与子 Agent，运行中会话显示 6px 油墨红呼吸脉冲点，不做本地文件树）；<br>• **中栏（编程对话，最小宽 `≥ 360px`）**：通透阅读舞台与无底线 `44px` 单行顶栏（展开左右栏、对话标题双击重命名、子 Agent 弹层、可点击 Git 分支/变更胶囊与新建对话），居中列宽 `min(100%, 880px)` 挂载宿主 `agent`；<br>• **右栏（代码与变更检视，默认 `440px`，可拖拽 `320–780px`）**：`md 12` `bgSurface` 悬浮卡，顶部下划线 Tab 栏承载「文件」（目录浏览 + 多标签带行号 CAS 文本编辑与媒体预览）、「变更」（Git 状态筛选 + 行/词级高亮 Diff）与「记忆」（`memoryPanel`），宽幅 `≥ 620px` 或放大态自动切为左右分栏，并预留后续远程终端/远端文件 Tab 扩展位；<br>• 三栏间 `12px` 隐形拖拽手柄（悬停 `3×36px` 胶囊、双击复位、键盘微调与 `localStorage` 记忆），支持中右互换、右栏一键放大（`Cmd/Ctrl+Shift+M`）并滑出保活对话抽屉；`≤ 1100px` 退化为带 `--uiScrim` 的左右侧滑抽屉（Work 嵌入覆盖层默认收起右栏，可随时展开） |
| 对话与执行时间线 | 居中阅读列宽 `min(100%, 880px)`；连续工具调用收束为可展开执行时间线，左侧 `1.5px borderDefault` 竖轨串联步骤，尾部 `tabular-nums` 展示耗时与增删行数 |
| 代码 Diff 块 | 容器 `bgNode` + `--uiSurfaceRim, --uiShadowNode`，圆角 `md 12`，头部无多余横线仅用 `fillSubtle` 底板区隔，正文使用 §2.4 双模式 `--uiDiffAdd*` / `--uiDiffDel*` 与 `--uiFontMono`（`tabular-nums slashed-zero`） |
| 终端输出块 | 底板采用 `--uiTerminalBg`（浅 `#F3F2EE` / 深 `#100F0F`），圆角 `md 12`，最大高 `280px` 内部滚动，退出码 `0` 用 `successTint`、非零用 `dangerTint` |
| 输入区 | 底部居中收起式悬浮浮岛：未聚焦且无草稿时收敛为紧凑单条胶囊（`max-width: 440px`、高 `42px`、圆角 `21px`），每次从其他页面切入 Harness 时主题色（`--uiBrand`）双光弧自顶部中点向左右对称绕转一周后柔和淡化，并在底部与两侧呈现错落漂移的多团漫反射外辉光（顶部无光、无硬描线），以人类平静呼吸节律（`5s` 周期，约 12 次/分）常驻明暗呼吸，右侧常驻 `ink` 发送/停止钮；点击、敲空格或有内容时以顺滑缓动展开至 `max-width: 660px`（圆角 `14px`）显露单行底栏（左下 `+` 功能弹层按钮［收纳添加附件 / `@` 引用上下文 / `/` 调用技能］紧邻模型选择框，窄宽度时模型框自动收敛为 `28px` 图标并在悬停/点击时浮层展开选模，始终保持单行不折行；右下依次为思考滑块［按模型显示］/上下文用量圆环/权限模式盾牌钮/语音钮/发送钮）且延续底部与两侧呼吸辉光，输入区高度随文本自动伸缩并封顶 `164px` 内部滚动 |

### 11.12 Coda for Science 界面规范（D51，双模式）

面向科研工作者的学术工作台（`packages/science/`），追求编辑部手稿质感与清晰认知层级：

| 部位 | 规格 |
|---|---|
| 论文工作区入口（减噪） | 左置 `scienceMark` + 标题，右侧收敛为 **`ink` 主按钮「新建论文工作区」** 与「打开已有工作区」次要钮；Zotero 只读状态与信源收件箱收敛为紧凑轻胶囊条，取消大面积常驻说明横幅；最近论文工作区卡片统一 `md 12` 圆角、间距 `12px`、叠 `--uiSurfaceRim`，指标改纯文字分隔 |
| 三栏学术工作区 | 整屏统一继承根部 `bgApp`（与 Bot 一致，`macGlass` 下直接透出原生液态玻璃不额外叠底）；左栏（默认 `248px`，可拖拽调宽 `200–420px`）与右栏（默认 `440px`，可拖拽调宽 `320–760px`）采用 `md 12` 圆角 `bgSurface` 悬浮停靠面板卡（叠 `--uiSurfaceRim, --uiShadowNode`），三栏间以 `12px` 透明呼吸间距承载隐形列宽拖拽手柄（悬停/拖拽时居中浮现 `3×36px` 圆角胶囊指示，支持双击复位、方向键/`Home` 键盘微调与 `localStorage` 记忆，拖拽期间屏蔽内嵌 PDF/`iframe` 指针抢占）；中栏（最小宽度 `≥ 360px`）保持通透阅读列（限宽 `760px`、上下 `14px` 滚动渐隐）、输入框正上方 `md 12` `bgNode` 情境化五态单色矢量状态条（`24×24` `textPrimary` 线性图标按思考推演/文献检索翻阅/图表像素扫描/信源与圆桌地球自转/流式文本输出自动切换，配流光状态文案、步数耗时与圆桌 `@席位` 快捷胶囊）及底部 `lg 18` 玻璃浮岛输入区（内嵌模式/模型/思考档位与发送钮）；左栏去原始目录路径噪音并支持两行标题；右栏顶部分段精简为「文献 / 文稿 / 图表 / 审校」四枚短标签，文献头收敛为标题 + 单行元信息 + 阅读模式/翻页/可折叠「工具」抽屉（已解析默认收起、未解析或 OCR 中自动展开，OCR 动作改用 `ink`/`secondary` 不滥用品牌红）；`≤ 1100px` 左右栏退化为带 `--uiScrim` 的侧滑抽屉 |
| 学术阅读排版 | 论文摘要、知识卡、右栏 Markdown 阅读与圆桌收束正文采用 `--uiFontProse (15/25)`，主标题与引用导语使用 **`--uiFontSerif`** |
| 异构多模型圆桌（严禁标题细线与卡片顶线） | **标题栏与下方席位卡之间不加横线，留白 `16px`；所有卡片圆角统一 `12px`、卡片间距 `12px`、严禁任何卡片顶沿细线；中栏会话左侧垂直居中配备与 Bot 同源的对话定位刻度条（自左向右驼峰伸长、右侧气泡预览）**：<br>1. **并发盲答（默认折叠卡片 + 弹窗查看）**：2–4 席位默认折叠为紧凑可点击 `bgNode` 摘要卡（3 行预览 + 节点色 `@席位` 徽章 + 卡内 `3px` 进度槽），点击以 `modalDialog` 弹窗展开查看完整回复并支持弹窗内一键切换席位/互评/收束/续答；<br>2. **匿名互评表决**：横向比例分布条（赞成 `success` / 保留 `warning` / 反对 `danger`）+ 单行评审列表，点击弹窗查看完整评议；<br>3. **主持结构化收束**：默认折叠为高一级表面 `bgElevated` 摘要卡（展示共识/分歧/待查证计数与 3 行摘要，配 `ink`「沉淀为知识卡」按钮），点击弹窗查看完整结构化共识/分歧表与收束正文；<br>4. **会话表格**：采用自然列宽 + 横向滚动（不压成超长窄条），右上角功能按钮在表格范围内粘性固定于右上角，点击展开以居中弹窗（`lg 18` + `--uiScrim`）展示而非最大化全屏 |
| 右栏检视与绘图留痕 | 顶部轻量下划线标签页（文献对照 / 知识卡 / 图表留痕）；PDF 与 OCR 分页对照区清晰页码锚点；图表留痕时间轴用等宽 `tabular-nums slashed-zero` 展示 SHA-256 指纹与版本号，脚本 diff 复用 §2.4 `--uiDiff*` |

## 12. 交互状态（纯净无外框，延续 D15）

**不画光学焦点环、不画 `outline`、不加 `border`、不用 `box-shadow` 模拟外框环**。鼠标与键盘状态统一靠底板变化或抬起表达；全局只写 `:focus-visible`，`:focus:not(:focus-visible)` 不显示任何焦点样式；禁止 `outline: none` 而不给底板替代。

| 状态 | 按钮 | 菜单行 / 侧栏导览 | 输入框 |
|---|---|---|---|
| 悬停 | 底板加深一级（§11.1） | 菜单 `fillDefault`（单激活互斥）；侧栏 `fillSubtle` | `fillStrong` |
| 按下 | 底板再深一级 + `scale 0.97`（80ms） | `fillStrong` | — |
| 键盘焦点（`:focus-visible`） | `secondary / ghost`：`brandTintStrong`；`ink`：`inkFillPressed`；`brand`：`brandFillPressed`；`danger`：`dangerTintHover` | `fillDefault`（单激活互斥） | 同聚焦抬起 |
| 聚焦（输入） | — | — | `bgElevated` + `--uiSurfaceRim, --uiShadowNode` + `--uiBrand` 光标 |
| 选中 | 当前工具：`fillStrong` | 菜单：`fillSubtle` + 对勾；侧栏：`fillDefault` + 字重 `600`（无左侧竖条） | — |
| 禁用 | `opacity: 0.4; cursor: not-allowed`，无悬停 | `textDisabled`，无悬停 | 同按钮 |
| 加载 | 图标位换 14 转圈（> 300ms 显示），锁宽，`aria-busy="true"` | 尾部转圈 | — |
| 错误 | — | — | `dangerTint` + 下方说明与 Tabler 图标 |

按钮、菜单行、下拉项、开关、复选、滑块、分段选择、状态标签、提示气泡、表单标签、设置导览与设置行文字等控件文字统一 `-webkit-user-select: none; user-select: none`（WebKit 内核 WebView 需带前缀），避免点按或拖动时误选；正文、输入框、代码块与对话内容保持可选。

## 13. 密度与移动端

- **双受控密度档**：
  - `default`（缺省）：控件 `32`、控件字号 `13`、阅读 `14`（学术 `15`），用于 Coda Bot、Work、Science 与官网；
  - `dense`（紧凑工作档，D50）：控件 `28`、输入圆角 `sm 8`、面板头 `36`，仅用于 **Coda Harness** 及画布节点属性检视区；`--uiFontScale`（85–125%）负责整体缩放。
- **移动端（≤ 640px，三端统一）**：控件高 `40`、点击区域 `≥ 44`、画布胶囊高 `48`；菜单行高 `44`（容器内边距 `6`、行间 `2px`）；所有对话框与工作窗转为底部弹层；触控设备（`pointer: coarse`）操作按钮常驻不依赖悬停。

### 13.1 共用前端的竖屏布局

沿用 v1.2 §13.1 全部规则：桌面是业务主线，窄屏由 CSS 断点与 `lib/viewport.ts` 驱动；Coda 输入区窄屏重排并保持软键盘贴底、会话不卸载；模型参数共用底部弹层；文件与编辑器使用 Dockview 最大化组切换；字符潮汐在触屏背景限 30fps / 1.5 DPR，后台停绘。

### 13.2 Android 首版 Coda

沿用 v1.2 §13.2 全部规则：独立移动导航（会话列表 / 昨日用量 / 聊天 / 详情 / 创作 / 设置），页面右滑进出配合下层左移 24%（Slow + OutExpo），浮窗从底进出，图片预览磨砂暗层，`-webkit-backdrop-filter` 前置书写，`codaNative.haptic` 系统触感反馈，桌面专属组件按需加载；色彩与字体自动继承 v2.0 暖纸 / Flexoki Black / 油墨红体系（聊天用户气泡改用 `--uiInkFill` + `--uiTextOnInk` 或 `--uiBrandFill` + `#FFFFFF`）。

## 14. 无障碍与 RTL

- **对比度**：文字 `≥ 4.50`、大字与控件本体边界 `≥ 3.00`（WCAG 2.x 硬底线），并用 APCA (Lc) 复核深色护眼阅读体验。
- **焦点与已知取舍**：键盘焦点只用底板变化满足 WCAG 2.4.7（AA），不满足 2.4.13（AAA）与部分无描边控件的 1.4.11（已接受，D15）；输入框始终带可见标签或占位符，节点选中另加实底编号徽章。
- **语义与 RTL**：颜色从不单独表达信息（节点编号、危险必带 Tabler 图标、有效/无效连线实/虚线区分）；纯图标按钮必带 `aria-label`；错误提示 `role="alert"` / `aria-live="polite"`，流式正文不逐字播报；RTL 一律使用逻辑属性，画布、代码、URL 与节点编号保持 LTR；严格遵守 `prefers-reduced-motion` 与 `prefers-reduced-transparency`。

## 15. Token 真值、自有 UI 原语与三端同步

### 15.1 命名与单一真值包 `@coda/tokens`（D12、D14、D54）

- 格式 `--ui` + 类别 + 角色 + 状态（`lowerCamelCase`）；原始色板只存在于 token 文件，组件只引用语义 token。
- 主题切换：`:root` 为浅色值，`html.dark` 覆盖为 Flexoki Black 深色值（官网另支持 `:root[data-theme="dark"]` 与 `prefers-color-scheme: dark`）。
- 零运行时依赖包 `packages/tokens`（`@coda/tokens`）已抽离落地，导出共享 `tokens.css`、`autoDark.css` 与纯 TS 常量 `index.ts`，由 `apps/desktop/web` 与 `apps/site` 直接引用，彻底根治多端人工复制漂移（D54）。

### 15.2 自有 UI 原语清单（第一标准，位于 `apps/desktop/web/src/components/ui/`）

桌面、独立 App、Work、Harness、Science 新界面统一消费以下自有原语，不再新增 Element Plus 依赖：
- **行动与导航**：`actionButton`、`segmentedRadio`、`dropdownMenu` / `dropdownItem` / `dropdownSubmenu`、`tooltipHint`
- **数据录入**：`textInput`、`numberInput`、`selectBox` / `selectGroup` / `selectOption`、`checkBox`、`toggleSwitch`、`rangeSlider`、`formField`
- **浮层与反馈**：`modalDialog`、`confirmDialog`、`popoverPanel`、`popConfirm`、`toast`、`inlineAlert`、`statusTag`、`dotBadge`、`progressBar`、`loadingMask`、`disclosureSection`、`imagePreview`

### 15.3 遗留 Element Plus 兼容映射（仅保留给历史组件与 `@form-create/element-ui`）

| `--el-*` | `--ui*` |
|---|---|
| `--el-bg-color` / `-page` / `-overlay` | `bgSurface` / `bgCanvas` / `bgElevated` |
| `--el-text-color-primary` / `-regular` / `-secondary` / `-placeholder` / `-disabled` | `textPrimary` / `textPrimary` / `textSecondary` / `textTertiary` / `textDisabled` |
| `--el-border-color` / `-light` / `-lighter` / `-extra-light` / `-dark` / `-darker` | `borderDefault` / `borderSubtle` ×3 / `borderControl` ×2（输入、按钮、弹出层边框全清为 none） |
| `--el-fill-color` / `-light` / `-lighter` / `-extra-light` / `-dark` / `-darker` / `-blank` | `fillDefault` / `fillSubtle` ×3 / `fillStrong` ×2 / `bgSurface` |
| `--el-color-primary` | `brandText`（点火 primary 覆盖为 `brandFill`，开关/复选框/滑块/进度覆盖为 `brand`） |
| `--el-color-primary-light-8` / `-light-9` / `-dark-2` | `brandTintStrong` / `brandTint` / `brandFillPressed` |
| `--el-color-danger` | `dangerText`（danger 按钮覆盖为淡底） |
| `--el-color-success` / `-warning` / `-info` | 对应 `Icon` 色（提示条用 `Tint + Text + Icon`） |
| `--el-border-radius-small` / `-base` / `-round` | `radiusSm` / `radiusControl` / `radiusFull`（卡片 `md 12`、浮层 `lg 18`） |
| `--el-box-shadow` / `-light` / `-lighter` / `-dark` | `shadowMenu` / `shadowFloat` / `shadowNode` / `shadowDialog` |
| `--el-font-family` / `--el-font-size-*` | `--uiFontSans` / 字号 token |
| `--el-mask-color` | `materialGlass`；`.el-overlay` 背景为 `scrim` |

### 15.4 TDesign

已彻底移除（D11），不再引入。

### 15.5 官网（`apps/site`）

- 只用原生语义 HTML 元素与展示样式，不引入任何第三方 UI 组件库，直接引用 `@coda/tokens` 完整语义 token（D14、D54），组件样式禁止裸色值、裸圆角、裸阴影，严格零 Emoji。

## 16. 决策记录

| # | 决策 | 结论 |
|---|---|---|
| D1 | 品牌色起点 | v1.0 确立红色品牌体系取代墨色与 `#409EFF`（v2.0 由 D55 升级为 Flexoki 油墨红） |
| D2 | 用户自定义主色 | 取消，删除主题色色块与取色器 |
| D3 | 圆角滑杆 | 删除，圆角严格受控，不提供用户调节 |
| D4 | 节点色数量 | 12 色 OKLCH，避开红色区 |
| D5 | 复制、剪切粘贴的编号 | 一律取新编号，号码永不复用，撤销删除恢复原编号 |
| D6 | 连线颜色 | 跟随源节点中间调 |
| D7 | 节点选中 | 节点色选中底板 + 实底徽章 |
| D8 | 输入框 | 无描边 `fillDefault` 底板 + 常驻标签，聚焦时抬起 |
| D9 | 字号 | 常规控件 13 / 阅读正文 14（v2.0 新增学术阅读 `prose 15`） |
| D10 | 早期系统字体约束 | v1.0–v1.2 使用系统字体不打包 Web 字体（v2.0 由 D45 演进为 `Google Sans` + `MiSans` + 学术衬线） |
| D11 | TDesign | 直接移除，不分阶段 |
| D12 | token 命名 | `--uiCamelCase` |
| D13 | 移动端对话框 | 底部弹层 |
| D14 | 轻量前端 token | 全端共用同一套语义 token（v2.0 由 D54 收敛至 `@coda/tokens`） |
| D15 | 键盘焦点（**v2.0 保留**） | 纯无外框，只改底板，不加光学焦点环与外描边 |
| D16 | 选中徽章 | 中间调实底 + `#18181B` 字 |
| D17 | 菜单行高 | 34（v2.0 补充相邻行 `2px` 呼吸间距与单激活互斥） |
| D18 | 早期红底主按钮 | v1.0 主按钮 `#D02E19`（v2.0 由 D44 + D55 升级为墨色主钮 + Flexoki `#AF3029` 点火双轨） |
| D19 | 早期深色同阶叠加 | v1.0 深色菜单与节点同底（v2.0 由 D43 升级为 Flexoki Black 950/900 拆阶 + 0.5px `--uiSurfaceRim`） |
| D20 | 危险色隔离 | 危险态永不实心 + 必带 Tabler 线性图标，与品牌处理方式彻底区分 |
| D21 | v1.1 取值对齐 | 阴影、材质 alpha、遮罩与曲线以实现为准 |
| D22 | 弹簧动效边界 | 只用于新内容到达与实体位移，回弹只作用于 `transform`（v2.0 由 D47 升级为三档 `linear()`） |
| D23 | 字号 token | `--uiFont*` / `--uiLine*` 乘 `--uiFontScale`，不写裸字号 |
| D24 | 顶层浮层 | `--uiZPopover 2050`、`--uiZNotification 2100` |
| D25 | Coda 卡牌与悬浮按钮（**v2.0 保留**） | 卡牌悬停上浮、悬浮按钮 `.floatButton` 悬停放大 `scale(1.08)` / 按下 `scale(0.94)` 是原则 4 保留例外；多选与拖放目标用 `2px` 品牌选区环 |
| D26 | 轻量对话框形态 | 普通对话框与确认框为宽 `300–360` 的居中竖向卡片，高度随内容 |
| D27 | 对话框间距与移动端断点 | 标题到正文 12；底部弹层与移动端菜单行在 `≤ 640px` 启用，三端统一 |
| D28 | 早期单一弹簧曲线 | v1.1 单一 `cubic-bezier(0.34,1.56,0.64,1)`（v2.0 由 D47 升级为三档物理 `linear()`） |
| D29 | 浅色遮罩 | 三端统一 `rgba(15,15,18,0.36)` |
| D30 | 早期全竖卡工作窗 | v1.1 全部工作窗竖卡（v2.0 由 D53 将复杂工作窗解绑为桌面双栏） |
| D31 | 早期工作窗分类栏 | v1.1 顶部图标分类栏（v2.0 复杂工作窗改左侧纯底板导览，窄屏折回顶部） |
| D32 | Work 首页入口 | 取消底部 Dock 与项目对话框，四角悬浮按钮（§11.8） |
| D33 | 早期 Work 标记 | v1.2 带 `>` 终端符的 `workMark`（v2.0 由 D52 重绘去终端符，改为节点流 Mark） |
| D34 | Work 项目卡片 | 悬停上浮 6 与 Coda 卡牌同属原则 4 例外，取消 3D 倾斜与高光 |
| D35 | Work 项目展示 | 默认瀑布流「排列」，可切指针跟随「幻灯片」，封面比例按目录名固定 |
| D36 | 官网展示档 | `apps/site` 专用 `--uiFontHero` / `--uiFontSection` / `--uiSpaceSection` |
| D37 | 官网下载主线 | 首屏下载 + 线稿形象，实心主按钮专给下载与运行 |
| D38 | 固定白纸 | `.uiPaperSurface` 恒定保持浅色暖纸黑字，深色下不变 |
| D39 | 界面音效 | 只用于实物隐喻一次性动作（小票走纸、撕纸），Web Audio 现场合成 |
| D40 | 字符潮汐参数 | 删除 8 个调参滑杆，背景固定使用内置默认参数 |
| D41 | 早期深色底色与定位条刻度 | 定位条刻度 `--uiTickIdle` / `--uiTickActive` 保留；深色底由 D43 升级至 Flexoki Black |
| D42 | 设置引导 | macOS 原生四周渐隐毛玻璃启动字标 + 真实界面五页高亮引导 + 墨色继续键 + 品牌工作台启用键 |
| **D43** | 微暖纸白、Flexoki Black 暗底、光学棱线与纯净去线 | 浅色 `#F7F6F4`、深色 Flexoki Black `#100F0F`（BG）/ `#1C1B1A`（950 面板与卡片）/ `#282726`（900 浮层）/ `#CECDC3`（200 护眼正文）；双模式引入 `0.5px` `--uiSurfaceRim`；混色改 `oklch`；**严禁卡片顶沿细线与标题栏下方的装饰分隔细线** |
| **D44** | Ink / Brand 双轨主操作 | 常规高频主操作用墨色实底 `--uiInkFill`（浅 `#191816` / 深 `#CECDC3`），油墨红 `#AF3029` 专留核心点火动作并加 `--uiBrandRim` |
| **D45** | Google Sans + MiSans + 学术衬线 | 西文/数字用 `Google Sans / Google Sans Flex`（SIL OFL 1.1 免费商用），中文用 `MiSans`（免费商用，关于页署名、严禁修改字形文件），学术衬线 `--uiFontSerif` 保持；补齐光学负字距与 `prose 15/25` |
| **D46** | 全站卡片统一 12px 与输入软矩形 | **全局所有卡片严格统一 `12px`（`--uiRadiusMd`）**；表单单行输入与选择器用 `10px`（`dense 8px`），行动按钮与导航保持 `full` 胶囊；统一标题→卡片 `16px`、卡片↔卡片 `12px` 间距 |
| **D47** | 三档物理 `linear()` 弹簧与 AI 微脉冲 | Snappy / Gentle / Playful 三档真实阻尼弹簧取代 10% 过冲贝塞尔；思考态改油墨红 6px 呼吸微脉冲 + 流式尾行渐显；收编 View Transitions API；**继续保留 D25 悬浮按钮 `scale(1.08)`** |
| **D48** | （已废弃）光学焦点环提案 | v2.0 定稿审阅决定不采用外环，全面维持 **D15 纯底板无外框键盘焦点** |
| **D49** | `macGlass` 双态材质正式入规范 | 区分通透控制浮岛（`--uiMaterialGlass`）、高不透明磨砂菜单（`--uiGlassMenu` 92%）与恒定实色重阅读窗口（设置/文献/Diff），双模式完整映射 |
| **D50** | Coda Harness 紧凑密度与 Diff 语义色 | 开放受控 `dense 28px` 密度档，新增浅/深双模式 `--uiDiffAdd*` / `--uiDiffDel*`、`--uiTerminalBg` 与执行时间线规范（§11.11） |
| **D51** | Coda for Science 学术界面与无顶线圆桌 | 入口减噪；长文引入 `--uiFontProse` 与 `--uiFontSerif`；圆桌席位复用 12 色徽章（无卡片顶线）、紧凑互评条与 900/Elevated 主持收束卡（§11.12） |
| **D52** | 全局禁止 Emoji 与四大产品图标体系 | 全局严禁 Emoji，全用 Tabler 单色线性 SVG；Coda Bot 沿用 `codaAvatar.svg` 二次元圆形头像，重绘 `workMark`（双节点贝塞尔流弧），新增 `harnessMark` / `scienceMark` 及滑动共享胶囊 |
| **D53** | 双栏复杂工作窗与菜单防粘连规范 | 复杂工作窗解绑为桌面 `720–860px` 左导览双栏，**选中态仅换底板不加左侧竖条**；菜单、下拉与导览列表相邻行统一留 **`2px` 间距**、**单激活高亮互斥**、选项行零外投影 |
| **D54** | `@coda/tokens` 单一真值与自有原语定标 | 抽离共享 token 包根治三端漂移；`components/ui/` 定为第一标准，Element Plus 降为兼容层 |
| **D55** | Flexoki 沉稳油墨红 50–900 体系 | 以 Flexoki Red 50–900（Light 600 `#AF3029` / Dark 400 `#D14D41` / Dark 文字 300 `#E8705F`）统一品牌与危险色源，品牌可实心点火，危险严守淡底 + Tabler 图标永不实心 |
| **D56** | 左侧垂直居中竖向悬浮一级入口胶囊 | 将一级入口胶囊 `modeSwitch` 置为视口左侧垂直居中竖向单列玻璃胶囊（宽 44px、四大产品 Mark + 右侧提示 + Y 轴 `--uiSpringSnappy` 共享滑动高亮），直接悬浮在各全幅页面之上（不切整条左轨底板），页面内容按 `--modeSwitchRailOffset` 避让 |

## 17. 实施现状与 v2.0 落地记录

### 现有实现位置

| 项目 | 位置 |
|---|---|
| 语义 Token 单一真值包（`@coda/tokens`） | `packages/tokens/src/{tokens.css,autoDark.css,index.ts}` |
| 桌面壳层、macGlass 与全局版式 / EP 兼容映射 | `apps/desktop/web/src/assets/{main.scss,elementCompat.scss}` |
| 自有 UI 原语（30 个组件） | `apps/desktop/web/src/components/ui/` |
| 官网专有样式扩展 | `apps/site/src/styles/tokens.css` |
| 节点底座（内缩 3px 进度槽）与画布编号 | `packages/nodeScaffold/src/nodeSkeleton.vue`、`packages/workbench/src/workspace/panels/canvas/index.vue` |
| 左侧垂直居中竖向一级入口、四大产品 Mark 与头像 | `apps/desktop/web/src/components/bot/{modeSwitch,botAvatar,workMark,harnessMark,scienceMark}.vue`、`src/assets/codaAvatar.svg` |
| Work、Harness 与 Science 前端包 | `packages/workbench/src/`、`packages/harness/src/`、`packages/science/src/` |

### v2.0 全量落地摘要（波次 1–3 已完成）

- **波次 1（Token 与基础底座）**：已落地 `@coda/tokens` 单一真值包并同步接入桌面与官网前端及原生壳层色值（`macChrome.rs`、`macSplash.rs`、`winChrome.js`）；落地微暖纸白浅底、Flexoki Black 暗底、Flexoki 油墨红、`--uiInkFill*`、`--uiSurfaceRim`、`--uiBrandRim`、`oklch` 混色、`--uiSpace10`、`--uiRadiusControl`、`--uiDiff*`、`--uiTerminalBg`、模式层 z-index、三档 `linear()` 弹簧、`Google Sans + MiSans + 学术衬线`字体栈及桌面/移动关于页与官网 `thirdPartyNotices.txt` 的字体合规署名声明。
- **波次 2（原语、双栏设置与左侧竖向切换胶囊）**：已完成 `components/ui/` 全量原语升级（`ink`/`brand`/`link` 按钮、`10px/8px` 软矩形输入、菜单 `2px` 呼吸间距与单激活高亮互斥、三档 `linear()` 弹簧、全站清除 D15 焦点外环）；重绘 `workMark` 并新增 `harnessMark`/`scienceMark`，将 `modeSwitch` 迁至左侧垂直居中竖向胶囊（Y 轴 `--uiSpringSnappy` 滑动高亮、`--modeSwitchRailOffset` 避让契约、左下恒定锚定 `userMenu`/`updateButton`、`setupGuide` 右侧聚光定位）；设置中心升级为无左侧竖条的桌面 720–860px 双栏工作窗。
- **波次 3（四大产品家族、节点生态与官网）**：完成 Coda Bot/Agent（6px 油墨红微脉冲、流式尾块渐显、Harness 执行时间线/代码 Diff/终端块、清除全部 Emoji 与焦点环）、Coda for Work 与全部节点/扩展/工具（内缩 3px 节点进度槽、素材库桌面双栏、全模式左轨避让、菜单防粘连与裸值清零）、Coda Harness（`dense 28px` 顶栏、空态 `harnessMark` 与最近工程行）、Coda for Science（入口减噪、左轨导轨槽与抽屉层级修正、衬线+prose 排版、无顶线三阶段圆桌、`figureInspector` SHA-256/Diff 与 `ocrWorkflowInspector` 债务清零）及官网全面同步。

## 18. 已知待补与后续项

原 v1.2→v2.0 的 7 项源码偏差已全部清零，以下为当前仍保留的后续资源/实测项：

| 项目 | 位置 | 说明 |
|---|---|---|
| Google Sans / MiSans 官方原版 WOFF2 自托管字形文件 | `packages/tokens/`（字体栈与 CSP `font-src 'self'`、关于页与 `thirdPartyNotices.txt` 署名均已就位） | 当前优先命中本机已装的 Google Sans / MiSans 并无缝回退系统原生字体；待引入未修改的官方原版 WOFF2 切片文件后即可在零本机字体环境下全端一致渲染 |
| 桌面壳层实机视觉走查 | `apps/desktop/shell`（macOS `macGlass` / Windows / Android） | 全端类型检查、独立模块包与多模式构建均已通过，待构建安装桌面 App 后进行浅/深双模式与各模块左轨避让实机目视验收 |
