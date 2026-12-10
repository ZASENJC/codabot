# Coda 设计规范 v3.0「辉光」（定稿）

全产品家族前端的唯一视觉与交互依据。v3.0 保留 v2.0 的骨架——间距与卡片间距硬规则、菜单 `2px` 呼吸间距与单激活（D53）、无外环键盘焦点（D15）、墨 / 品牌色双轨主操作（D44）、危险永不实心（D20）、全局零 Emoji（D52）、卡片无顶线（D43）与左侧竖向一级入口（D56）——换掉让界面显得古板、泛黄、「AI 味」重的部分：中性色改为 **OKLCH 264° 冷中性**（浅 `#F4F6F8` / 深石墨 `#0D0E11`）；品牌色由油墨红换为 **淡蓝 Coda Blue**（本色 `#86C5FA`），红色只代表危险，选中、开启与进度交给墨色；控件、卡片与输入框**零阴影零棱线**，层级交给表面明度，阴影只留 Float / Modal 两档与滑钮；圆角拉开 **12 / 16 / 24 / 28** 梯度且任何状态不变形；按钮按下有真实的下沉与回弹；以 Coda Harness 输入浮岛的光云为起点建立 **G0–G3 辉光**语言，光只表示「正在发生」。

- **数值真值**：统一由单一真值包 `packages/tokens`（`@coda/tokens`，D54）导出 `tokens.css` / `autoDark.css` / `index.ts`，由 `apps/desktop/web` 与 `apps/site` 直接消费；`apps/desktop/web/src/assets/main.scss` 仅保留桌面/移动运行壳层、`macGlass` 双态材质与全局弹窗/设置版式，`apps/site/src/styles/tokens.css` 仅保留官网展示档 token，不再多处复制维护。本文表格中的弹簧曲线采样值、阴影分层等长数值以 `tokens.css` 为准，不在本文重复。
- **改规范的方式**：先改本文与 §16 决策，再改 token 文件与组件；改数值时同步写变更记录。对比度按 WCAG 2.x 相对亮度公式计算（sRGB → 线性 → `L = 0.2126R + 0.7152G + 0.0722B`，比值 `(L1 + 0.05) / (L2 + 0.05)`），半透明填充先按 alpha 合成到实际底色再算，保留两位小数；并以 APCA (Lc) 作感知辅助校验。所有新增或变更的视觉规范必须同步给出**浅色（Light）与深色（Dark）双模式**完整定义。

## 变更记录

### v3.0「辉光」（2026-12-06，定稿）

- **冷中性去黄（D57）**：中性色改为 OKLCH 色相 264°、彩度 ≤ 0.016：浅色画布 `#F4F6F8`、表面与浮层纯白；深色三阶石墨 `#0D0E11` → `#17181C` → `#1F2125`（对话框内叠加层 `#282A2F`），深色正文 `#E7E9EE`（对画布 15.89）。微暖纸白、Flexoki Black 与 `rgba(25,24,22,…)` 暖填充全部退役。
- **Coda Blue 与墨色强调（D58、D69）**：品牌色由油墨红换为 OKLCH 245° 十一阶淡蓝 Coda Blue；本色 400 `#86C5FA` 作两模式点火填充，配深蓝字 `#0B233B`（8.64）；浅色图形 `#2F8ADC`、浅色文字 `#246EB7`，深色图形与文字 `#86C5FA`；新增 `--uiBrandContainer` / `--uiOnBrandContainer`。信息色并入 Coda Blue，红色只代表危险。新增墨色强调 `--uiAccent` / `--uiOnAccent`，接管开关、复选、单选、滑块、进度、标签页指示条与菜单对勾；开关形制保持现状，只换开启色。
- **辉光（D59、D66）**：以 Harness 输入浮岛光云为起点统一为 G0 静 / G1 点火微光 / G2 光云 / G3 绽放与思考光点；光云改为三轴独立漂移、5s 呼吸并随吸气鼓起、强弱 500ms 渐变，AI 回复中满档外扩为最亮状态；切入 Harness 时光云整层渐显，不播入场动画；新增 `--uiGlow*` token（§2.7、§9.4）。
- **色调代替阴影（D60）**：移除 `--uiSurfaceRim`、`--uiGlassRim`、`--uiShadowNode`、`--uiBrandRim`、`--uiInputFocusShadow`（保留一个版本的空值别名）；阴影只剩 `--uiShadowFloat`、`--uiShadowModal` 与滑钮 `--uiShadowKnob`，深色浮层带 `1px` 7% 白细边 `--uiHairline`；`--uiShadowMenu` 并入 Float，`--uiShadowDialog` 更名 Modal。
- **圆角梯度与按下质感（D61、D68）**：控件 12 / 卡片 16 / 浮层 24 / 对话框 28（新增 `--uiRadiusXl`、`--uiRadiusXs`），按下、选中与展开都不改圆角；按下 90ms 下沉 `0.5px`、缩放 0.96–0.98 并叠 12% 内容色，松开走 Press 弹簧回弹。
- **字体与尺寸（D62）**：标题启用 Google Sans Flex 的 ROND 圆润轴（展示 50 / 页面标题 40 / 对话框标题 30 / 卡片标题 20），正文 15/24、控件 14/20（新增 `--uiFontControl`），标题阶梯上调为 15 / 18 / 24 / 36，等宽改 Google Sans Code 13/20；默认控件 36（新增 `--uiControl*`），菜单行左右内边距 12。
- **统一状态层与输入聚焦（D63、D64）**：悬停 8% / 聚焦 12% / 按下 12% / 拖拽 16% 叠内容色（`--uiState*`）；中性控件键盘焦点为品牌色 16% 底板，不加外环；输入聚焦只让底板变亮一阶、字段标签加深，不加底线、外环与阴影。
- **弹簧（D65）**：Snappy 180ms ζ0.9 / Gentle 370ms ζ0.9 / Bouncy 430ms ζ0.8（新增）/ Playful 370ms ζ0.6 / Press 350ms ζ0.5（新增），另加效果弹簧 Effects 230ms（新增）；按下段 `--uiDurationPress` 90ms；不支持 `linear()` 时回退 `--uiEaseStandard`。
- **反色 Toast 与 Tooltip（D67）**：新增 `--uiInverseSurface` / `--uiInverseText` / `--uiInverseBrand`。
- **Diff 删除词级高亮校正**：浅色 `--uiDiffDelStrong` 定为 `#FECBC4`，使 `#B3241F` 词级文字达到 4.56（提案稿 `#FEC6BE` 只有 4.40）。
- **分波落地**：W1（token 换值、兼容别名与原生壳层色值同步）、W2（自有原语）、W3（辉光组件）与 W4（别名清理、暖色收拢、产品代码走查）已完成，详见 §17；实机浅深双模式验收见 §18。原语以外的产品组件保留 v2.0 的结构与尺寸，取值已对齐 v3.0（色值、圆角、字号、弹簧、焦点底板与选中语法）。
- **W2 落地修订（2026-12-06）**：开关保持现有 `36 × 20` 形制只换墨色；`dense` 定为「各降一档」（默认 36 → 32、`small` 32 → 28），与 Harness 现有控件高度一致；Toast 的错误与警告保留淡底，普通 / 成功 / 信息走反色面；Tooltip 无阴影、默认延迟 400ms；新增 `--uiFocusPlate`、`--uiShadowPress` / `--uiShadowPressStrong`、`--uiKnobPressed`；点火按钮 G1 微光提前在 W2 落地。
- **W3 落地修订（2026-12-06）**：Coda 输入条卡片底色是半透明填充，光云亮起时在光云之上垫一层不透明的同色底（macOS 玻璃下为 92% 菜单玻璃色），光只从卡片四周透出；Coda 对话区纵向改为 `overflow: clip visible`，让光从输入条底边向下透出。Science 输入浮岛外加一层 `inputHalo` 承载光云，亮起时卡片换 `uiGlassMenu` 并卸下 Float 阴影。G3 先接两处：Coda 任务规划全部完成（从清单图标放射）、模块首次下载完成（从该行开关处放射）。圆桌各席位的思考状态也改用思考光点；Harness 工具时间线的「运行中」小点不是思考态，保留 6px。
- **Harness 排版修订（2026-12-06，D70）**：页面外边距四边统一 `12`（此前顶边固定让出 `40` 标题带，与底边不对等），顶边只在窗口按钮会压到卡片时让出；三栏顶栏统一 `44` 无上内边距；右栏拆为检视面与远程面，远程不再与「文件 / 变更 / 记忆」共用一条 Tab 栏，中栏顶栏的「展开右栏」与「远程」两个按钮改为一组面板开关；远程面顶栏合并原主机栏，同步状态条移到底部；左栏「新建对话」改为行按钮、去掉底部分隔线；空对话欢迎语垂直居中；空态与远程侧边栏改用同一套外边距。
- **辉光实机修订（2026-12-06）**：
  - 深色模式光云过亮。深色光源由 400 `#86C5FA` 改为与浅色相同的 500 `#5AABF1`，光云三档透明度降到 36% / 20% / 7%（约为浅色的六成），`--uiGlowCometCore` 降到 50%。
  - 入场光彗原先贴着轮廓外侧绕行，长条光在转角处随切线转向，过于显眼。先后试过两种方案，实机仍觉得生硬：一是卡片下沿内侧绕行的圆形柔光，二是卡片背后的同形灯板沿小椭圆晃一圈。
  - 最终取消入场动画，切入时光云整层渐显（`--uiGlowFade` 900ms），`--uiGlowComet` / `--uiGlowCometEase` 随之删除。
  - `--uiGlowCometMid` / `--uiGlowCometSoft` 不再有使用方，已删除。
- **三产品共用会话图片生成色散点阵占位动效（2026-12-09）**：新增 `apps/desktop/web/src/components/ui/imageGenCard.vue`（与工具解析辅助 `imageGenMeta.ts`），服务 Coda Bot（含 Coda Cloud `liteCoda.vue` 与移动端）、Coda Harness（`codacli`、`agy` ACP 与远程 CC，经 `HarnessHost.components.imageGenCard` 注入）及 Coda for Science（`generateImage` 与 `runScienceFigure` 绘图态，经 `ScienceHost.components.imageGenCard` 注入）。采用 WebGL2 渲染 5.0 秒无缝循环的三段斜向折射光带与六边形 RGB 三色色散圆点阵（预乘透明羽化边缘，自动按目标画幅保持正圆点阵与等距圆角；深色模式为 `#1A1B20` 深石墨底 + 珠光银灰波带 + RGB 色散点阵，浅色模式切换为 `#E7ECF2` 冷银瓷雾底 + 亮白珠光波带 + 棱镜减色微色散点阵），顶部附三点波浪↔旋转三角加载图标与左向右渐变擦除状态文案；完整遵循 `prefers-reduced-motion`（定格单帧静图、零 rAF）、离屏 / 后台 / `macLiveResizing` 自动停帧，WebGL2 不可用时降级为 CSS 点阵波纹材质。
- **四产品共用沉浸式空间图片编辑器（2026-12-09）**：新增 `apps/desktop/web/src/components/ui/imageEditor/`（`index.vue`、`prismaticCanvas.vue`、`taperedSlider.vue`、`editorApi.ts`、`editorPresets.ts`、`editorContext.ts`），统一服务 Coda Bot（会话 Markdown 图片、工作区媒体、图片附件、引用预览与 Coda Cloud 本地编辑）、Coda Harness（会话图片、ACP 草稿图片附件、右栏文件检视图片编辑覆写与远程文件预览）、Coda for Work 画布工作台（`imageNode` / `imageGenerationNode` 全屏打开并回写新建连线节点/宫格切分节点，及项目「库」图片预览编辑）与 Coda for Science（单模型/圆桌会话图片与右栏科研图表预览编辑），由各模块宿主契约经可选 `components.imageEditor` 注入。界面采用当前图片模糊环境背板、直角（`0px`）画布舞台、左侧悬浮工具条滑动圆形高亮与磨砂悬停提示、无边框动态上下羽化遮罩浮动控制栏、展开编辑栏时的 `perspective(1200px) rotateY(-9.5deg)` 空间透视与悬停绘画自动展平、水滴锥形画笔粗细滑杆，以及 AI 编辑生成时的 WebGL 弧形棱镜色散扫光；全部功能项严格对齐项目既有能力——客户端本地能力（画面标记、比例裁切、旋转翻转、宫格切分、缩放平移、撤销重做、复制与导出）与本机工作区 AI 图片能力（描述修改、红区涂抹蒙版局部重绘、8 组光影重打预设/主光轮廓光控制、10 组多角度重拍预设/机位景别焦段控制），线上 Web 与无本地工作区预览自动收起 AI 项仅保留本地编辑；完整适配 `prefers-reduced-motion`、`prefers-reduced-transparency`、D15 无外环焦点与窄屏底部面板。
- **Harness 与 Science 三栏底板重排（2026-12-09，D71）**：桌面三栏工作区（Coda Harness 与 Coda for Science）取消左栏卡片底色（直接承接 `--uiBgApp` / `macGlass`），中栏与右栏共用一张 `md 16` `bgSurface` 圆角底板（`.workspacePlate`），右栏在共用底板内保留 `6px` 边距并自带 `12px`（`--uiRadiusControl`）圆角分割底板，以轻微明度区隔（浅色叠 `--uiFillSubtle`，深色叠 `70% --uiFillSubtle`）划分检视/远程区与对话舞台；右栏面板头在共用底板内收为 `36px`（`dense` 面板头）使按钮与左/中 `44px` 顶栏贴齐，中栏内嵌卡片（Harness Diff 块与 ACP 卡、Science 回复卡/圆桌席位卡/状态条/席位配置条）改用 `fillSubtle`，底部输入浮岛在 `bgSurface` 上以不透明叠加 `fillSubtle` 保持光云亮起时的清晰轮廓；Harness 顶栏内核滑块改用 `--uiFillDefault` + `--uiSegIndicator`、右栏内嵌代码编辑器与 Diff 卡圆角收为 `sm 8`，Science 右栏文稿工具栏/大纲轨与图表底栏改为透明以融入分割底板。
- **中性底板 10-bit 色深支持与 `--uiBgSplitPlate`（2026-12-09，D72）**：将 Harness 与 Science 共用的右栏分割底板抽离为 `@coda/tokens` 语义 Token `--uiBgSplitPlate`（浅 `rgba(20,23,29,0.04)` / 深 `rgba(231,233,238,0.035)`；`macGlass` 下浅 `0.045` / 深 `0.0455`），消除组件内 `color-mix(in srgb, ...)` 的 8-bit 混色量化；同时在 `tokens.css`、`autoDark.css`、`main.scss`（`macGlass` 及减弱透明度回退）与 `index.html` 启动底板中，通过 `@supports (color: oklch(0.5 0 0))` 与 `@media (min-color: 10), (color-gamut: p3), (dynamic-range: high)` 为全部中性底板与填充提供 **OKLCH 264° 浮点高色深层**（8-bit sRGB 回退值保持完全一致，10-bit / Display P3 / HDR 显示下消除暗石墨与冷浅灰相邻层级的 8-bit 量化色相偏移与阶梯）；macOS 原生 `macChrome.rs` 底层色膜同步切换为 Display P3 浮点色值与 `RGBA16Float` `CALayer`；`--uiTerminalBg`（xterm 主题解析）与 `.uiPaperSurface`（2D Canvas 小票 PNG 导出）维持 8-bit 兼容写法。
- **全面下线字符潮汐背景（2026-12-10）**：移除客户端与官网的全部字符潮汐代码与视觉设计（D40 退役），Work 首页、协作空间空态与官网首屏直接承接纯色/通透底面（`--uiBgApp` / `--uiBgCanvas`），官网首屏直接展示 `logoMark.svg` 品牌线稿形象。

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
- **Coda Harness 升级为三栏悬浮停靠工作台（2026-12-05，与远程 VPS 侧边栏融合）**：对齐 §11.12 Science 三栏停靠卡骨架升级 `packages/harness/`（`HarnessHost` v5），整屏继承 `--uiBgApp` 衔接 `macGlass` 与左侧 `--modeSwitchRailOffset`：左栏（默认 `248px`，可拖拽 `200–400px`）采用 `md 12` `bgSurface` 悬浮卡聚焦多工程切换、活跃工程历史会话与子 Agent 导航；中栏（`≥ 360px`）保留通透对话舞台与单行顶栏（含对话标题双击重命名、镜像状态标记、重连胶囊与可点击 Git 分支切换胶囊）；右栏（默认 `440px`，可拖拽 `320–780px`）采用可扩展下划线 Tab 停靠卡承载「文件」（多标签带行号 CAS 编辑器与媒体预览，窄屏弹层目录、宽屏左代码右可收起/调宽目录）、「变更」（原生 `/api/harness/git/{status,diff,branches,checkout}` 单行号自动折行可展开上下文 Diff 与分支切换，窄屏弹层、宽屏左 Diff 右可收起/调宽目录）、「记忆」（`memoryPanel`），并默认接入「远程」终端与「远端文件」标签（空态页保留「连接远程 VPS」与停靠远程侧边栏），同时支持 `Cmd/Ctrl+K` 居中全局快速搜索弹窗、中右互换、右栏一键放大（`Cmd/Ctrl+Shift+M`）并从右侧滑出保活对话抽屉与 `≤ 1100px` 窄屏左右侧滑抽屉。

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
2. **光即状态，像在呼吸**：辉光只表示「正在发生」——AI 在想、在写、在跑，或主输入正在被使用。光只有 Coda Blue 一种颜色，几团光各自漂移、按平静呼吸的节律明暗，每次都略有不同；静止的界面不发光，光永远不是唯一的信息（§9.4，D59）。
3. **色调代替阴影**：同一平面内的层级只靠表面明度区分（画布 → 表面 → 浮层）；阴影只回答「它是否浮在内容之上」，控件、卡片、输入框零阴影零棱线（§7，D60）。不画 1px 平面外框，**不画光学焦点环**（D15），**严禁在圆角卡片顶沿贴附细线或色条、严禁侧栏选中项左侧竖条、严禁标题栏与下方卡片之间的横线分割**；唯一保留的平面细线是停靠面板之间的分隔、菜单分组分割线与设置行间细线。
4. **干净的中性，一抹淡蓝**：中性色不带暖黄倾向，白天像纸、夜里像石墨；Coda Blue 只用于点火、光与记号（光标、未读点、产品 Mark）；选中、开启与进度交给墨色；红色只留给危险。颜色越少，出现时越有分量（§2，D57、D58、D69）。
5. **按下有实感，形状不变**：按钮按下时下沉、压暗，松开带一点回弹；按钮与 Chip 始终是胶囊，图标按钮与一级导航始终是圆，按下、选中与展开都不改圆角（§6、§11.1，D61、D68）。
6. **舒展而不松散**：圆角随层级增大，正文 15px，默认控件 36px；信息密度靠排布与分组维持，不靠缩小字号，Coda Harness 仍可用 `dense` 档（§13）。
7. **状态只改底板**：悬停、键盘焦点、按下统一叠状态层，选中换底板，不改变占位尺寸、不加描边环（例外：可点击卡片悬停上浮 3px、Coda 实体卡牌悬停上浮，以及悬浮按钮 `.floatButton` 悬停 `scale(1.08)`，D25、D34）。
8. **全局零 Emoji**：**全仓界面、按钮、菜单、徽章、卡片与提示严禁使用任何 Emoji 图标或杂乱 Unicode 符号**；图形表达统一采用 `@tabler/icons-vue` 单色线性 SVG 或四大产品几何 Mark（D52）。
9. **深浅色同等雕琢**：每个 token 同时定义浅色与深色取值并分别实测对比度；深色下光源换成更亮的本色，光在暗处才是光。
10. **性能即手感**：常规动画只动 `transform`、`opacity`（整层切换另允许 `clip-path` 与 View Transitions）；光云只动 `translate`、`scale`、`opacity`，不用 `filter: blur`；画布节点不做阴影或尺寸动画，远景缩小时降级渲染；窗口实时缩放（`macLiveResizing`）、后台标签页与离屏时暂停离屏模糊与光云。
11. **一核四韵**（D50–D52）：Coda Bot、Work、Harness、Science 共用同一套 token 与同一种光云，气质差别只在密度、阅读排版与光云亮起的时机。

## 2. 颜色系统（冷中性 × Coda Blue × 墨色强调）

### 2.1 中性色：表面与填充（D57）

中性色取 OKLCH 色相 264°（极淡的蓝灰）、彩度 0.004–0.016：比纯灰多一点屏幕感，又不会发蓝。浅色表面直接用纯白，深色用三阶石墨。

| Token | 浅色 Light | 深色 Dark（石墨） | 用途与层差说明 |
|---|---|---|---|
| `--uiBgCanvas` | `#F4F6F8` | `#0D0E11` | 应用底色、画布底色、停靠面板之间的缝 |
| `--uiBgSurface` | `#FFFFFF` | `#17181C` | 停靠面板、共用底板、侧栏卡、卡片（浅对 canvas 1.08；深对 canvas 1.09） |
| `--uiBgNode` | `#FFFFFF` | `#17181C` | 全局卡片与画布节点（与 surface 同值，零阴影零棱线） |
| `--uiBgSplitPlate` | `rgba(20,23,29,0.04)` → 白底 `#F6F6F6` | `rgba(231,233,238,0.035)` → surface 上 `#1E1F23` | 共用底板内嵌分割底板（Harness / Science 右栏，D71 / D72；浅 1.08 / 深 1.08，低于 `bgElevated`） |
| `--uiBgElevated` | `#FFFFFF` | `#1F2125` | 菜单、下拉、弹出层、对话框、输入浮岛（深对 surface 1.10） |
| `--uiBgElevatedHigh` | `#FFFFFF` | `#282A2F` | 对话框里再弹出的菜单（深对 elevated 1.12） |
| `--uiInputFocusBg` | `rgba(20,23,29,0.03)` → 白底 `#F8F8F8` | `#303338` | 输入框 / 选择器聚焦底板：比 `fillDefault` 亮一阶（深对 elevated 1.27，正文 10.44、占位 4.00） |
| `--uiBgFixedWhite` | `#FFFFFF` | `#FFFFFF` | 恒定白底：二维码卡片、品牌标志底板、固定白纸小票 |
| `--uiFillSubtle` | `rgba(20,23,29,0.04)` → 白底 `#F6F6F6` | `rgba(231,233,238,0.05)` → elevated 上 `#292B2F` | ghost 悬停底、列表与菜单选中项、微弱内嵌块 |
| `--uiFillDefault` | `rgba(20,23,29,0.065)` → `#F0F0F0` | `rgba(231,233,238,0.08)` → `#2F3135` | 次要按钮、输入框底板、菜单激活行、分段控件底 |
| `--uiFillStrong` | `rgba(20,23,29,0.10)` → `#E8E8E8` | `rgba(231,233,238,0.12)` → `#37393D` | 输入框悬停、开关关闭轨道、选中 Chip 与切换按钮、导航指示块 |
| `--uiSegIndicator` | `#FFFFFF` | `#383B41` | 分段控件选中滑块（无阴影） |
| `--uiCanvasDot` | `#CFD1D5` | `#282A2F` | 画布点阵 1px 装饰点 |
| `--uiTerminalBg` | `#F0F1F4` | `#0D0E11` | Coda Harness 终端输出块中性底板 |

三档填充对浅色白底亮度比分别为 `1.08 / 1.14 / 1.23`，对深色 `bgElevated` 为 `1.14 / 1.24 / 1.39`。`fillStrong` 上只放 `textPrimary`、`textSecondary` 和图标，不放 `textTertiary`。

**10-bit / 广色域浮点底板（D72）**：上表 8-bit 十六进制 / `rgba()` 作为所有 8-bit sRGB 设备的兼容基线；在 `@supports (color: oklch(0.5 0 0))` 且 `@media (min-color: 10), (color-gamut: p3), (dynamic-range: high)` 下，`tokens.css`、`autoDark.css` 与 `main.scss`（`macGlass` 半透底板及减弱透明度回退）将上述中性底板与填充渐进升级为精确的 **OKLCH 264° 浮点值**（浅色画布 `oklch(0.9718 0.0036 264)`、表面 `oklch(1 0 264)`、深墨叠层基底 `oklch(0.2042 0.0129 264 / α)`；深色画布 `oklch(0.1640 0.0064 264)`、表面 `oklch(0.2105 0.0076 264)`、浮层 `oklch(0.2473 0.0081 264)`、叠加 `oklch(0.2850 0.0094 264)`、聚焦 `oklch(0.3202 0.0096 264)`、滑块 `oklch(0.3520 0.0102 264)`、浅灰叠层基底 `oklch(0.9339 0.0071 264 / α)`）。每档浮点值舍入回 8-bit sRGB 均与上表 hex 完全一致，同时在 10-bit / Display P3 / HDR 渲染管线中保留 >8-bit 浮点精度，避免浅色分割底板退化为无色相纯灰或深色石墨相邻层级出现色相偏移与 8-bit 阶梯；`--uiTerminalBg`（xterm 主题解析）与 `.uiPaperSurface`（2D Canvas 小票 PNG 导出）维持 8-bit 写法以保证解析兼容。

### 2.2 中性色：文字、分隔线与刻度

| Token | 浅色 Light | 浅色对比度（canvas / surface / fillDefault `#F0F0F0`） | 深色 Dark | 深色对比度（canvas / surface / elevated） |
|---|---|---|---|---|
| `--uiTextPrimary` | `#14171D` | 16.57 / 17.95 / 15.75 | `#E7E9EE` | 15.89 / 14.60 / 13.27 |
| `--uiTextSecondary` | `#4B5059` | 7.48 / 8.11 / 7.11 | `#AFB3BB` | 9.18 / 8.44 / 7.67 |
| `--uiTextTertiary` | `#686D77` | 4.80 / 5.19 / 4.56 | `#8C919A` | 6.10 / 5.60 / 5.09 |
| `--uiTextDisabled` | `#A9ACB3` | 2.10 / 2.27 / 1.99 | `#52555C` | 2.59 / 2.38 / 2.16 |
| `--uiBorderControl` | `#82868E` | 3.37 / 3.65 / 3.20 | `#71757C` | 4.17 / 3.83 / 3.48 |
| `--uiBorderDefault` | `#DDE0E4` | 1.22 / 1.32 / — | `#33353B` | 1.57 / 1.45 / 1.32（仅停靠面板之间） |
| `--uiBorderSubtle` | `#EAEBEE` | 1.10 / 1.19 / — | `#27292D` | 1.32 / 1.22 / 1.11（仅菜单分割线与设置行间） |
| `--uiTickIdle` | `#B5B7BD` | 1.85 / — / — | `#33353B` | 1.57 / — / — |
| `--uiTickActive` | `#4B5059` | 7.48 / — / — | `#AFB3BB` | 9.18 / — / — |

文字目标 `≥ 4.50`，表达状态的图形与控件本体边界目标 `≥ 3.00`。`--uiTickIdle` / `--uiTickActive` 只用于 Coda 对话定位条刻度（悬停项用 `textPrimary`，D41）。`borderStrong` 保持废弃。

### 2.3 墨色强调与 Coda Blue（D44、D58、D69）

**A. 墨色：常规主操作与控件强调**

| Token | 浅色 Light | 深色 Dark | 用途与实测对比度 |
|---|---|---|---|
| `--uiInkFill` | `#14171D` | `#E7E9EE` | 常规主按钮底色（保存、确认、继续、新建、发送）；`textOnInk` 在其上 17.95 / 15.89 |
| `--uiInkFillPressed` | `#000000` | `#C9CCD3` | 按下底色；21.00 / 12.00 |
| `--uiTextOnInk` | `#FFFFFF` | `#0D0E11` | 墨色主按钮上的文字与图标 |
| `--uiAccent` | `#14171D` | `#E7E9EE` | 控件强调：开关开启轨道、复选与单选选中、滑块已选段、进度填充、标签页指示条、菜单对勾 |
| `--uiOnAccent` | `#FFFFFF` | `#0D0E11` | `accent` 上的滑块、对勾与圆点 |

墨色按钮不再有独立悬停色：悬停叠 8% 内容色（§12）。v2.0 的 `--uiInkFillHover` 已在 W4 删除，原引用处展开为 `color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk))`。

**B. Coda Blue 十一阶（OKLCH 色相 245°，暗阶渐移至 258°）**

暗阶色相从 245° 渐移到 258°，深蓝不发青，也不超出 sRGB 色域。

| 阶位 | 色值 | OKLCH（L / C / h） | 对 `#FFFFFF` | 对 `#0D0E11` | 角色定位 |
|---|---|---|---|---|---|
| 50 | `#F0F8FF` | 0.975 / 0.013 / 244 | 1.07 | 17.99 | 浅色品牌淡底、信息淡底 |
| 100 | `#DEEFFF` | 0.944 / 0.028 / 246 | 1.17 | 16.45 | 浅色 `brandContainer` |
| 200 | `#C5E4FF` | 0.905 / 0.050 / 245 | 1.32 | 14.63 | 深色 `onBrandContainer` |
| 300 | `#A7D5FE` | 0.855 / 0.075 / 246 | 1.55 | 12.49 | 浅色反色面上的品牌字、深色信息文字 |
| **400 本色** | `#86C5FA` | 0.801 / 0.099 / 245 | 1.85 | 10.46 | **两模式点火填充**；深色图形与文字；深色光源 |
| 500 | `#5AABF1` | 0.720 / 0.130 / 247 | 2.46 | 7.84 | 点火按下；浅色光源 |
| 600 | `#2F8ADC` | 0.620 / 0.150 / 250 | 3.63 | 5.32 | 浅色图形：光标、未读点、思考光点、产品 Mark、信息图标 |
| 700 | `#246EB7` | 0.531 / 0.135 / 252 | 5.26 | 3.67 | 浅色品牌文字、信息文字 |
| 800 | `#20538D` | 0.439 / 0.110 / 254 | 7.83 | 2.47 | 浅色 `onBrandContainer`；深色反色面上的品牌字 |
| 900 | `#1C3B63` | 0.350 / 0.079 / 256 | 11.32 | 1.71 | 深色 `brandContainer` |
| 950 | `#132643` | 0.269 / 0.060 / 259 | 15.15 | 1.27 | 深色品牌淡底、信息淡底 |

**C. 品牌语义映射**

| Token | 浅色 Light | 深色 Dark | 用途与实测对比度 |
|---|---|---|---|
| `--uiBrand` | `#2F8ADC`（600） | `#86C5FA`（400） | 图形与记号：输入光标、未读点、思考光点、产品 Mark 焦点、拖出连线、选区框；浅对白 3.63 / canvas 3.35；深对 canvas 10.46 / surface 9.61 / elevated 8.74 |
| `--uiBrandFill` | `#86C5FA`（400） | `#86C5FA`（400） | 点火主按钮底色（运行 / 生成、官网下载、首次启用模块），两模式共用 |
| `--uiBrandFillPressed` | `#5AABF1`（500） | `#5AABF1`（500） | 点火按钮按下；深蓝字 6.47 |
| `--uiTextOnBrand` | `#0B233B` | `#0B233B` | 点火按钮上的深蓝字与图标，对本色 **8.64** |
| `--uiBrandText` | `#246EB7`（700） | `#86C5FA`（400） | 品牌文字；浅对白 **5.26** / canvas **4.86**；深对 canvas **10.46** / elevated **8.74** |
| `--uiBrandContainer` | `#DEEFFF`（100） | `#1C3B63`（900） | tonal 按钮、语音输入整条、拖放目标与品牌强调淡底 |
| `--uiOnBrandContainer` | `#20538D`（800） | `#C5E4FF`（200） | container 上的文字与图标；**6.67** / **8.58** |
| `--uiBrandTint` | `#F0F8FF`（50） | `#132643`（950） | 品牌大面积淡底；其上 `brandText` **4.91** / **8.21** |

- **规则 1**：每个区域最多一个实心主按钮；日常高频操作用 `ink`，只有真正触发核心生产、下载或首次启用的唯一动作才用 `brand`。
- **规则 2（D69）**：Coda Blue 只出现在三类地方——**点火**（`brand` 按钮）、**光**（G1–G3 与思考光点）、**记号**（输入光标、未读点、产品 Mark、语音输入与拖放目标淡底、键盘焦点底板）。开关、复选、单选、滑块、进度、标签页指示条与菜单对勾用 `--uiAccent`；选中 Chip 与切换按钮用 `fillStrong`；链接是主文字加 35% 下划线。
- **规则 3**：品牌色不做大面积背景，大面积只能用 `--uiBrandTint` / `--uiBrandContainer`。
- **键盘焦点底板**：中性控件的键盘焦点为品牌色 16% 叠在当前底色上（`color-mix(in srgb, var(--uiBrand) 16%, <底色>)`；浅色白底合成 `#DEECF9`，主文字 14.93；深色 elevated 上合成 `#2F3B47`，主文字 9.41），不加外环（D15）。Token 为 `--uiFocusPlate`（`color-mix(in srgb, var(--uiBrand) 16%, transparent)`），直接叠在组件现有底色上。
- **已删除的 v2.0 名字（W4）**：`--uiBrandTintStrong` 的引用全部改为 `--uiBrandContainer`；`--uiBrandFillHover` 的引用展开为 `color-mix(in srgb, var(--uiBrandFill) 92%, var(--uiTextOnBrand))`。

### 2.4 语义色与代码 Diff 语义色（浅 / 深双模式完整对照）

**通用语义色（淡底 + 深字 + Tabler 线性图标）**

| 角色 | 浅色 淡底 / 文字 / 图标 | 浅色对比度（文对底 / 图对底） | 深色 淡底 / 文字 / 图标 | 深色对比度（文对底 / 文对 surface / 图对底） |
|---|---|---|---|---|
| **danger（红，只代表危险）** | `#FEF0ED` / `#B3241F` / `#DF2B26` | 5.93 / 4.19 | `#3E1511` / `#FEABA0` / `#FF6C5E` | 8.75 / 9.75 / 5.73 |
| danger 悬停淡底 | `#FEE2DE` | 文 5.38 / 图 3.80 | `#541410` | 文 7.78 / 图 5.09 |
| **warning** | `#FFF1E1` / `#7D5000` / `#A96D00` | 6.27 / 3.88 | `#352206` / `#FEC57E` / `#E49921` | 9.76 / 11.41 / 6.42 |
| **success** | `#E5FAEA` / `#0A6D37` / `#0F944C` | 5.90 / 3.58 | `#112D1A` / `#99E6AD` / `#54C57A` | 10.10 / 12.06 / 6.82 |
| **info（= Coda Blue 50 / 700 / 600）** | `#F0F8FF` / `#246EB7` / `#2F8ADC` | 4.91 / 3.38 | `#132643` / `#A7D5FE` / `#86C5FA` | 9.81 / 11.48 / 8.21 |

Token 名为 `--ui{Danger|Warning|Success|Info}{Tint|Text|Icon}`，另有 `--uiDangerTintHover`。

**危险色隔离（D20、D58）**：红色从此只代表危险——报错、失败、删除；品牌换成 Coda Blue 后，界面里出现的红一定是出了问题。危险永远只用「淡底 + 危险色文字 + 必带 Tabler 危险/删除图标」，危险确认按钮也永不实心填底。信息色与品牌同为 Coda Blue，「提示信息」与品牌本来就是同一种语气。

**代码 Diff 语义色（用于 Coda Harness 与 Coda for Science 脚本 diff，D50）**

| Token | 浅色 淡底 / 词级高亮 / 文字 | 浅色对比度（行 / 词） | 深色 淡底 / 词级高亮 / 文字 | 深色对比度（行 / 词） |
|---|---|---|---|---|
| `--uiDiffAdd{Tint\|Strong\|Text}` | `#E5FAEA` / `#BDEFCB` / `#0A6D37` | 5.90 / 5.03 | `#112D1A` / `#1A4428` / `#99E6AD` | 10.10 / 7.51 |
| `--uiDiffDel{Tint\|Strong\|Text}` | `#FEF0ED` / `#FECBC4` / `#B3241F` | 5.93 / 4.56 | `#3E1511` / `#5A1A14` / `#FEABA0` | 8.75 / 7.25 |

### 2.5 固定白纸（D38）

小票这类实物纸张不随主题变化：深色主题下也是白纸黑字。纸张根元素加全局类 `.uiPaperSurface`，重设为 v3.0 浅色值（`--uiBgCanvas: #F4F6F8`、`--uiBgElevated: #FFFFFF`、`--uiTextPrimary: #14171D`、`--uiBrand: #2F8ADC`、浅色三档填充、四档文字、分隔线与品牌淡底 / container），纸上组件照常只引用语义 token；阴影不重设，跟随当前主题。

### 2.6 反色面（Toast、Tooltip，D67）

| Token | 浅色 Light | 深色 Dark | 用途与实测对比度 |
|---|---|---|---|
| `--uiInverseSurface` | `#1C1F25` | `#E7E9EE` | Toast、Tooltip 底色 |
| `--uiInverseText` | `#F4F6F8` | `#14171D` | 反色面上的文字与图标；15.24 / 14.78 |
| `--uiInverseBrand` | `#A7D5FE`（300） | `#20538D`（800） | 反色面上的操作文字（如「撤销」）；10.68 / 6.44 |

### 2.7 辉光色（只有 Coda Blue，D59）

光云不引入新色相：每档都是 Coda Blue 光源的透明度，两种模式都用 500 `#5AABF1` 作光源（浅色下淡蓝不至于在白底上看不见，深色下不会像发光灯带），等价于 `color-mix(in oklch, 光源 N%, transparent)`。深色透明度约为浅色的六成，让光像映在暗处背景上的一层光晕。浓度以 Harness `messageInput.vue` 光云的悬停值与绕转值为起点提高约六成；静息不单独定义色值，而是整层透明度乘 `--uiGlowRest`（0.84）。

| Token | 浅色（光源 `#5AABF1`） | 深色（光源 `#5AABF1`） | 用于 |
|---|---|---|---|
| `--uiGlowCore` | 60% | 36% | 光云核心（满档） |
| `--uiGlowMid` | 34% | 20% | 光云中层、G1 第二层 |
| `--uiGlowSoft` | 12% | 7% | 光云外缘 |
| `--uiGlowCometCore` | 80% | 50% | G1 主层、G3 绽放核心 |

## 3. 节点色板、编号与跨产品身份色复用

每个新建节点拿到画布内递增、永不复用的编号 `serial`；颜色由编号推导：`colorIndex = ((serial − 1) × 5) mod 12`。相邻编号在色相环上相隔约 122°，任意连续 12 个编号颜色互不相同。颜色从不单独承载信息，编号徽章才是身份标识。

### 3.1 色板（12 色，D4）

色相从 65° 到 335°，步长 24.5°，完整避开危险红所在的 5°–50°。每色四层：淡底 Tint、文字 Text、中间调 Mid、选中底板 Selected。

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
- v3.0 实测复核：徽章文字对淡底最低 `6.17`（浅）/ `8.55`（深）；中间调对新画布最低 `3.17`（浅 `#F4F6F8`）/ `5.45`（深 `#0D0E11`）；选中徽章两套主题均用 `--uiOnNodeSolid` (`#18181B`)，对中间调实底最低 `4.62 / 5.00`（D16）。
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
| 分组节点 | 不编号、不着色：`bgNode` 上叠 `fillSubtle`，无描边，圆角 `md 16`，标题 12px `textSecondary` |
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

## 4. 字体与光学排版（D9、D23、D45、D62）

### 4.1 字体选型、授权合规与字体栈

- **西文与数字：`Google Sans` / `Google Sans Flex`**（**SIL Open Font License 1.1 开源免费商用**，无需付费授权；支持免费商用、应用内嵌与网页分发，保留 OFL 版权声明且不单独售卖字体文件本身）。同类开源 OFL 备选：`Plus Jakarta Sans`、`DM Sans`、`Inter`、`Geist`。
- **中文正文与界面：`MiSans`**（**小米官方全球免费商用，允许嵌入桌面软件、App 与网页**）。合规硬约束：① 必须在应用「设置 → 关于 / 字体与开源声明」中**特别注明使用了 MiSans 字体**并保留版权许可声明；② **严禁二次修改或魔改字体文件轮廓**（桌面 Tauri / Android 可直接内嵌官方原版字体文件，线上 Web 与官网优先通过小米官方 HyperOS CDN 按 `unicode-range` 切片加载并保留系统字体回退）；③ 严禁单独转售或作为字体包再分发。
- **等宽：`Google Sans Code`**（SIL OFL 1.1，与 Google Sans 同一家族），回退 `JetBrains Mono` 与系统等宽字体（D62）。
- **学术衬线：`--uiFontSerif` 保持**（Coda for Science 论文摘要、长文阅读与圆桌收束结论卡）。
- **ROND 圆润轴（D62）**：Google Sans Flex 的 ROND 轴只给标题与展示字号打开：`--uiRondDisplay` 50、`--uiRondHeading` 40、`--uiRondTitle` 30、`--uiRondTitleSm` 20，正文与控件保持 0；以 `font-variation-settings: "ROND" var(--uiRondTitle)` 引用。ROND 只影响拉丁字形与数字，中文字形不变；未命中 Google Sans Flex 时该设置被忽略。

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

/* 等宽栈（v3.0 改为 Google Sans Code 起） */
--uiFontMono: "Google Sans Code", "JetBrains Mono", ui-monospace, "SF Mono", "Cascadia Mono", Menlo, Consolas, monospace;
```

`:lang()` 覆盖繁中、日、韩、俄、法等语言栈时，一律保持**西文 `Google Sans` 在前、对应文种字体在后**，同步更新 `html[lang]`。

### 4.2 字号阶梯与光学字距

| 档位 | 字号 / 行高 token（均乘 `--uiFontScale`） | 值 | 字重 | 光学字距 | ROND | 用途 |
|---|---|---|---|---|---|---|
| caption | `--uiFontCaption` / `--uiLineCaption` | 11 / 16 | 500（徽章 600） | `+0.01em` | 0 | 徽章、时间戳、元指标 |
| label | `--uiFontLabel` / `--uiLineLabel` | 12 / 16 | 500 | `0`（全大写 `+0.04em`） | 0 | 辅助标签、说明、快捷键 |
| bodySm | `--uiFontBodySm` / `--uiLineBodySm` | 13 / 20 | 400 / 500 | `0` | 0 | `dense` 控件、节点内容 |
| control | `--uiFontControl` / `--uiLineControl` | 14 / 20 | 500 | `0` | 0 | 按钮、菜单、输入框（v3.0 新增，D62） |
| body | `--uiFontBody` / `--uiLineBody` | 15 / 24 | 400 | `0` | 0 | 阅读正文：对话消息、文档、对话框说明 |
| prose | `--uiFontProse` / `--uiLineProse` | 16 / 26 | 400 | `0` | 0 | Science 文献对照、知识卡与圆桌收束长文（标题配衬线） |
| titleSm | `--uiFontTitleSm` / `--uiLineTitleSm` | 15 / 22 | 600 | `-0.005em` | 20 | 卡片标题、小节标题 |
| title | `--uiFontTitle` / `--uiLineTitle` | 18 / 26 | 600 | `-0.01em` | 30 | 对话框标题、分区标题 |
| heading | `--uiFontHeading` / `--uiLineHeading` | 24 / 30 | 600 | `-0.02em` | 40 | 页面标题（`--uiFontDisplayFamily`） |
| display | `--uiFontDisplay` / `--uiLineDisplay` | 36 / 42 | 600 | `-0.03em` | 50 | 首页大标题、空态（`--uiFontDisplayFamily`） |
| mono | `--uiFontMonoSize` / `--uiLineMono` | 13 / 20 | 400 | `0` | — | 代码、Diff、路径、哈希、小票（Google Sans Code） |

### 4.3 排版细则

- 所有字号 token 乘以 `--uiFontScale`（默认 1，设置中 85–125%），组件不写裸字号（D23）；字重只用 `400 / 500 / 600`。
- 标题默认 `text-wrap: balance`，长正文与对话说明默认 `text-wrap: pretty`；正文容器渐进启用 `text-autospace: normal`。
- 所有数字场景（编号、缩放、价格、耗时、表格、Token 计数）用 `tabular-nums`；哈希、密钥与代码行号追加 `slashed-zero`。
- 触控设备上的输入框字号提到 `16px`，避免 iOS 聚焦时自动放大页面。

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
| `--uiSpace20` | 20 | 正文到底部按钮、画布点阵间距 |
| `--uiSpace24` | 24 | 对话框与工作窗四边内边距（v3.0）、设置页分区内边距 |
| `--uiSpace32` | 32 | 页面分区 |
| `--uiSpace40` / `48` / `64` | 40 / 48 / 64 | 首页大区块、欢迎页 |

以 4px 为主网格，6 与 10 为受控特例；菜单行左右内边距为组件级 token `--uiMenuItemPaddingX: 12px`（v3.0 起，= 内缩 18 − 容器 6），仅用于菜单族的行、分组标题与分割线左右 margin。

**统一卡片与标题间距硬规则**：
- **标题栏 → 下方内容/卡片区**：统一 `16px`（`--uiSpace16`），**严禁在标题栏底部加细线分割**；
- **同级卡片之间**（圆桌席位、工作区卡片、Diff 与终端卡、对比卡）：统一 `12px`（`--uiSpace12`），仅 Work 首页大卡片瀑布流保持 `16px`；
- **卡片内部**：常规内边距 `16px`（`dense` `12px`），卡片内区块间距 `12px`。

## 6. 圆角梯度与形制（D3、D61）

圆角随层级增大：控件 12、卡片 16、浮层 24、对话框 28；按钮与 Chip 是胶囊，图标按钮与一级导航是圆。**任何状态（悬停、按下、选中、展开）都不改圆角**，按下的反馈交给下沉与回弹（§11.1）。

| Token | 值 | 严格适用范围 |
|---|---|---|
| `--uiRadiusXs` | `4px` | 行内代码高亮、迷你色块与图例方块、小地图节点 |
| `--uiRadiusSm` | `8px` | Tooltip、标签、缩略图、代码块、`dense` 单行输入框 |
| `--uiRadiusControl` | `12px` | 单行输入框、选择器触发器、数值步进器、搜索框、卡片内嵌媒体（`16 − 4` 同心） |
| `--uiRadiusMd`（`--uiRadiusCard`） | **`16px`** | **全局所有卡片**（画布节点、项目卡、展示卡、圆桌席位卡、主持收束卡、Diff 卡、终端卡、对比卡、停靠悬浮卡）、多行输入框、消息气泡、浮动面板、提示条 |
| `--uiRadiusLg` | `24px` | 浮层：菜单、下拉、弹出层、Toast、移动端底部弹层上沿 |
| `--uiRadiusXl` | `28px` | 对话框、工作窗、输入浮岛 |
| `--uiRadiusFull` | `9999px` | 胶囊与圆：所有按钮、图标按钮、Chip、分段控件、开关、徽章、一级入口导航轨与指示块、独立悬浮工具条 |
| 例外 | `5px` | 复选框（`18×18`） |

**全局卡片圆角红线**：凡是卡片一律 `16px`，严禁混用其他值。

**同心规则**：内边距小于外圆角时，内圆角 = 外圆角 − 内边距（对话框 `28 − 12 = 16` 的内嵌卡片；卡片 `16 − 4 = 12` 的内嵌媒体；菜单 `24 − 6 = 18` 的菜单行，行高 36 正好是胶囊）；内边距不小于外圆角时，内层用自身组件 token。消息气泡尾角 `6`（主人消息右下、Coda 回复左上）。不提供用户圆角滑杆（D3），禁止 `calc()` 派生新圆角值。现代 WebView 引擎渐进支持 `corner-shape: squircle`，数值不变。

## 7. 阴影、表面层级、双态材质与遮罩（D49、D60）

### 7.1 表面层级与两档阴影（浅 / 深双模式）

同一平面内的层级靠表面明度：画布 → 表面 → 浮层，浅色是灰白到纯白，深色是三阶石墨。只有脱离文档流、浮在内容之上的东西才有阴影，而且只有两档。深色下阴影几乎看不见，所以浮层额外带 `1px` 白色 7% 细边 `--uiHairline`，浅色下这条边透明。唯一的控件例外是滑块的白色滑钮。

| 层级 | 底色 | 阴影 | 用于 |
|---|---|---|---|
| e0 画布 | `--uiBgCanvas` | 无 | 应用底、画布、停靠面板之间的缝 |
| e1 表面 | `--uiBgSurface` / `--uiBgNode` | 无 | 卡片、停靠面板、画布节点、Diff 卡、终端卡、侧栏卡 |
| e2 浮层 | `--uiBgElevated` | `--uiShadowFloat` | 菜单、下拉、弹出层、Toast、一级导航轨、悬浮按钮、画布胶囊、输入浮岛（光云未亮时）、拖起中的节点 |
| e3 模态 | `--uiBgElevated` | `--uiShadowModal` | 对话框、工作窗、抽屉、底部弹层 |
| e4 叠加 | `--uiBgElevatedHigh` | `--uiShadowFloat` | 对话框里再弹出的菜单 |

| Token | 浅色 Light | 深色 Dark | 说明 |
|---|---|---|---|
| `--uiShadowFloat` | `inset 0 0 0 1px var(--uiHairline), 0 2px 6px -2px var(--uiShadowSoft), 0 12px 32px -8px var(--uiShadowColor)` | 同式，取深色分量 | e2 / e4 浮层 |
| `--uiShadowModal` | `inset 0 0 0 1px var(--uiHairline), 0 4px 12px -4px var(--uiShadowSoft), 0 28px 64px -12px var(--uiShadowColor)` | 同式，取深色分量 | e3 模态 |
| `--uiShadowKnob` | `0 0 0 0.5px var(--uiShadowSoft), 0 1px 3px var(--uiShadowColor), 0 4px 10px var(--uiShadowSoft)` | 同式 | 只给滑块白色滑钮 |
| `--uiShadowPress` / `--uiShadowPressStrong` | `inset 0 1px 2px` 黑 10% / 26% | 黑 40% / 26% | 按下时按钮顶部的 1px 内阴影（§11.1），Strong 给 `ink` 与 `brand`；不是投影 |
| `--uiKnobPressed` | `#E9EBEF` | 同值 | 滑钮拖动中的略暗白 |
| `--uiShadowColor` | `rgba(16,18,24,0.14)` | `rgba(0,0,0,0.56)` | 阴影主色 |
| `--uiShadowSoft` | `rgba(16,18,24,0.06)` | `rgba(0,0,0,0.32)` | 阴影近层 |
| `--uiHairline` | `rgba(255,255,255,0)` | `rgba(255,255,255,0.07)` | 浮层白细边（只在深色可见） |
| `--uiCardTintMix` / `--uiFolderTintMix` | `14%` / `9%` | `7%` / `5%` | Coda 卡牌与分组牌淡色：`color-mix(in oklch, <头像色> var(--uiCardTintMix), var(--uiBgElevated))` |

**已删除（W4）**：`--uiSurfaceRim`、`--uiGlassRim`、`--uiBrandRim`、`--uiShadowNode`、`--uiInputFocusShadow`（W1 起为空阴影，引用处从阴影列表中去掉，列表为空时写 `none`）；`--uiShadowMenu` 的引用改为 `--uiShadowFloat`，`--uiShadowDialog` 的引用改为 `--uiShadowModal`。画布节点只在被拖起时临时获得 Float 阴影。

### 7.2 双态材质协议（实色底座 vs macOS `macGlass`，D49）

| 材质角色 | 常规实色底座（Win / Linux / Android / Web） | macOS 液态玻璃（`html.macGlass` + `macChrome.rs`） | 使用约束 |
|---|---|---|---|
| `--uiBgApp` | 浅 `#F4F6F8` / 深 `#0D0E11`（10-bit 下为 OKLCH 264° 浮点值） | `transparent`（透出原生 `NSGlassEffectView` + 浅 72% / 深 76% 原生色膜，`macChrome.rs` 以对应 Display P3 浮点色值与 `RGBA16Float` `CALayer` 渲染） | 主题圆形切换期间短暂切回实色保证边界清晰 |
| `--uiMaterialGlass` | 浅 `rgba(255,255,255,0.78)` / 深 `rgba(31,33,37,0.74)` + `blur(20px) saturate(180%)` | 浅 `rgba(255,255,255,0.74)` / 深 `rgba(23,24,28,0.78)` + 同上 | **仅用于控制浮岛**（一级导航轨、悬浮按钮、画布胶囊、Coda 输入条），每屏主视口 ≤ 4 块 |
| `--uiGlassMenu` | `var(--uiBgElevated)`（实色） | 浅 `rgba(255,255,255,0.92)` / 深 `rgba(31,33,37,0.92)` + `blur(24px) saturate(160%)` | 菜单、弹出层、轻量确认框；92% 不透明度保障清晰度 |
| 重阅读窗口 | `var(--uiBgElevated)` | **保持实色 `var(--uiBgElevated)`** | 设置中心、科研文献、代码 Diff、长文编辑绝不透底模糊 |
| `--uiScrim` / `Strong` | 浅 `rgba(13,14,17,0.32)` / `0.72` | 深 `rgba(0,0,0,0.60)` / `0.82`（灯箱 `Strong` 叠 `blur(12px)`） | 遮罩层 |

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
| `--uiZModeOverlay` | 1500 | 模块页内的浮窗与抽屉（Work 浮窗 Agent、Science 收件箱等）、设置引导遮罩层 |
| 托管弹层基底 | 2000 | `modalDialog` / 遗留 Element Plus 弹窗基底（`ElConfigProvider zIndex=2000`） |
| `--uiZPopover` | 2050 | 压过对话框的弹出层与下拉选择器（D24） |
| `--uiZNotification` | 2100 | 通知、Toast、报错与昨日用量胶囊（D24） |
| `--uiZWindowControls` | 2200 | Windows 融合标题栏窗口控制按钮与上沿缩放热区 |
| `--uiZTransitionMask` | 3000 | 模式切换与全屏展开遮罩 |

组件代码不得手写 100 以上的裸值，一律引用上述 token。

## 9. 动效、辉光与物理交互

### 9.1 常规过渡 token

| Token | 值 | 用于 |
|---|---|---|
| `--uiDurationInstant` | 80ms | 复选、开关的颜色切换 |
| `--uiDurationPress` | 90ms | 按下段：下沉、缩放与压暗（`--uiEaseStandard`，不用弹簧） |
| `--uiDurationFast` | 140ms | 悬停、状态层、底板变化、输入聚焦 |
| `--uiDurationBase` | 200ms | 菜单 / 弹出层淡入、复选对勾描边 |
| `--uiDurationEffects` / `--uiEaseEffects` | 230ms / 效果弹簧 | 颜色、透明度与光强变化，退出淡出（不回弹） |
| `--uiDurationSlow` | 280ms | 对话框、面板、底部弹层、消息次要元素淡入 |
| `--uiDurationFold` | 380ms | Coda 卡牌栏分组展开与收起（双方向同速） |
| `--uiDurationShimmer` / `--uiDurationPulse` | `1.8s` / `1.6s` | 循环态扫光；`Pulse` 为 v2.0 思考微脉冲遗留，W3 由思考光点（§9.4）取代 |
| `--uiEaseStandard` | `cubic-bezier(0.2, 0, 0, 1)` | 通用状态变化；不支持 `linear()` 时所有弹簧的回退曲线 |
| `--uiEaseEnter` | `cubic-bezier(0, 0, 0, 1)` | 进入 |
| `--uiEaseExit` | `cubic-bezier(0.3, 0, 1, 1)` | 退出（约进入的 0.7 倍时长） |
| `--uiEaseOutExpo` | `cubic-bezier(0.16, 1, 0.3, 1)` | 不回弹的整体顶起、滑入、展开与淡入 |
| `--uiEaseInOut` | `cubic-bezier(0.65, 0, 0.35, 1)` | 对称缓入缓出，用于分组收起与组内补位 |

### 9.2 基本规则

- 菜单和弹出层：从触发点 `scale(0.96 → 1)` + 淡入，走 Gentle 弹簧，`transform-origin` 指向触发器；退出只淡出（效果弹簧）。
- 只动 `transform` 与 `opacity`，底板与状态层过渡用 `background-color` / `opacity` 140ms。例外：设置中心内容高度变化用 Slow + OutExpo，小节折叠用 `grid-template-rows` `0fr ↔ 1fr` 同曲线。节点卡片不做阴影、尺寸或 filter 动画。

### 9.3 五档空间弹簧 + 效果弹簧（CSS `linear()`，D65）

按阻尼比 ζ 与刚度 k 采样为 CSS `linear()`，在 `@supports (animation-timing-function: linear(0, 1))` 下启用，不支持时回退 `--uiEaseStandard`。曲线采样值以 `packages/tokens/src/tokens.css` 与 `index.ts` 的 `uiMotion` 为准。

| 档位 | 时长 / 阻尼 | 用于 |
|---|---|---|
| `--uiSpringSnappy` | `180ms`（ζ 0.9） | 开关、分段滑块、标签页指示条、Chip 对勾展开、离散档位吸附 |
| `--uiSpringGentle` | `370ms`（ζ 0.9） | 菜单与弹出层进入、对话消息到达、工作窗 / 抽屉滑入、进度推进、Coda 实体位移 |
| `--uiSpringBouncy` | `430ms`（ζ 0.8，新增） | 一级导航指示块滑动（约 1.4% 过冲）、单选圆点弹出、可点击卡片悬停上浮 |
| `--uiSpringPlayful` | `370ms`（ζ 0.6） | 仅限拟物时刻：Toast 弹入、小票撕下 FLIP 居中、Coda 卡牌开合、报错通知 |
| `--uiSpringPress` | `350ms`（ζ 0.5，k 1400，新增） | 按键松开回弹（缩放过冲约 0.5%） |
| `--uiEaseEffects` | `230ms`（效果弹簧，不回弹） | 颜色、透明度、光强与退出淡出 |

- 空间弹簧只作用于位置、尺寸与缩放；颜色与透明度走效果弹簧。按下的那一段不用弹簧，用 `--uiDurationPress` + `--uiEaseStandard`，手指按下去要立刻有反应。
- 编排错峰每项间隔 `30ms`，最多错峰 8 项；主体后 160ms 内淡入次要元素；错误提示可短促横向抖动（约 420ms，`--uiEaseOutExpo`），不循环。
- v2.0 的 Snappy / Gentle / Playful 名称保留、参数换新；`--uiDurationSpring` / `--uiEaseSpring` 仍指向 Gentle。

### 9.4 辉光与 AI 状态（D59、D66）

辉光只表示「正在发生」。以 Coda Harness 输入浮岛原有光云（v2.0 `messageInput.vue` 的 `harnessGlowField`，W3 起由共享 `glowField` 取代）为起点改良：保留颜色、位置与呼吸节律，入场的对称双光团绕转改为整层渐显，每团光的漂移拆成三条独立周期，强弱切换改为渐变，吸气时光层微微鼓起。卡片边缘没有描边光环，背景也不铺渐变。

| 级别 | 构成 | 参数 | 只用在 |
|---|---|---|---|
| **G0 静** | 无光 | — | 默认状态：所有卡片、菜单、列表、文字、静态图标 |
| **G1 微光** | 点火按钮下方一层淡蓝柔光 | `--uiGlowG1`；按下收紧为 `--uiGlowG1Pressed`；进出走效果弹簧 | `brand` 按钮的悬停与键盘聚焦，底色不变 |
| **G2 光云** | 五团淡蓝径向光，藏在浮岛卡片下方 | 满档 `--uiGlowCore / Mid / Soft`，静息整层 × `--uiGlowRest`；AI 回复中再外扩 `--uiGlowLiveSpread`；三轴独立漂移；`--uiGlowBreath` 呼吸并随吸气鼓起 | Harness 收起式浮岛与 Android 辉光输入浮岛常驻（Android 在 AI 回复与长按语音时流动，语音胶囊随音量鼓起，§13.2）；Coda Bot 桌面与 Science 输入浮岛在 AI 回复中亮起。每个视口最多一处 |
| **G3 绽放** | 从触发点放射的一团淡蓝光 | 径向渐变 `--uiGlowCometCore` → `--uiGlowMid` → `--uiGlowSoft` → 透明，`scale(0.2 → 2.4)` + 淡出，`--uiGlowBloom` 900ms，播放一次 | 一次性时刻：任务完成、模块首次启用 |
| **思考光点** | `8px` Coda Blue 实心点（`--uiBrand`）+ `32px` 光云 | 与 G2 同一呼吸（5s，随机抖动，吸气时放大到 1.06）；文字扫光 `--uiDurationShimmer` | AI 思考中，取代 v2.0 的 6px 油墨红微脉冲 |

**G2 光云参数**

- **布局**：五团光云以 Harness 布局为底加大——左 40% × 70、中左 36% × 66、中右 40% × 68、右 36% × 68、游移 36% × 64（宽为浮岛宽度百分比，高为 px）；光云中心贴着卡片底边，底边外探 33–37px，两侧外探 18px；径向渐变四段停点 0 / 30 / 56 / 76%，柔边来自渐变自身。相邻光云大幅重叠、透明度下限 0.55，光带不会断成几截。
- **漂移**：每团三条往复动画分别写在 CSS `translate`、`scale`、`opacity` 三个属性上，互不覆盖——位移 ±6–20px（周期 9.7–19.3s）、缩放 `0.95 × 1.04 ↔ 1.07 × 0.94`（6.1–11.9s）、透明度 0.55–1.0（5.9–9.1s），都用 ease-in-out 往返；15 个周期互不相同，每次挂载随机相位。
- **呼吸**：整层 `--uiGlowBreath` 5s 一次（约每分钟 12 次）：呼气 44% → 停顿 14% → 吸气 36% → 屏息 6%；吸气时以卡片底边为原点放大到 `1.015 × 1.10`。每次呼吸时长在 4.6–5.4s、谷值在 0.56–0.64 之间随机抖动，呼气时光不会淡到看不见。
- **强弱**：静息整层透明度 `--uiGlowRest` 0.84；悬停与聚焦 500ms（`--uiGlowLevelDuration`，`--uiEaseStandard`）渐变到 1.0；**AI 回复中是最亮的状态**：1.0 并以底边为原点外扩到 `--uiGlowLiveSpread`（`scale(1.04, 1.35)`，700ms），同时发送键变为停止键。
- **亮起与熄灭**：Coda Bot 与 Science 在 AI 回复开始时从底边中点 `scale(0.16, 0.55)` 向两侧铺开（`--uiGlowSpread` 900ms）；结束时 `--uiGlowFade` 900ms 缓慢淡出，像一次长呼气。光云亮起时浮岛卸下 Float 阴影，由光托起。
- **切入**：从其他一级入口切进 Harness 时不播入场动画，光云整层从 0 渐显（`--uiGlowFade` 900ms，与熄灭同一缓动 `cubic-bezier(0.4, 0, 0.2, 1)`）；光云原本亮着时也重新渐显一次。渐显期间关掉整层的透明度过渡，由这段动画单独负责。

**预算、性能与降级**

- **预算**：每个视口最多一处光云；G1 只给点火按钮；G3 不循环；光永远不是唯一的信息，必须同时有文字或图标状态。
- **性能**：光云只动 `translate`、`scale`、`opacity`，不触发布局与重绘；不用 `filter: blur`。卡片实体层盖在光云之上，免去 `mask` 裁切。后台标签页、离屏与 `macLiveResizing` 时暂停。
- **浅色与深色**：两种模式光源都是 500 `#5AABF1`。浅色静息核心约 32%，像打在纸上的天光；深色透明度约为浅色的六成（静息核心约 19%），像映在暗处背景上的一层光晕，不做成发光灯带。
- **降级**：`prefers-reduced-motion` 下不渐显、不铺开、不漂移、不呼吸，光云直接静止在静息强度；`prefers-reduced-transparency` 与强制配色模式下关闭光云，浮岛回到 Float 阴影。

**其他 AI 状态**

- **流式正文揭示**：最新到达的 Markdown 块采用 `120ms` 渐显过渡，不引起整段重排闪烁；停止生成立即定格。
- **工具链与圆桌推演**：运行态扫光，完成后以 `Snappy` 收束为单行摘要并附 `tabular-nums` 耗时。

### 9.5 View Transitions 与模式切换

- **主题切换**：使用 `document.startViewTransition()` 配合柔和模糊与渐显过渡（`--uiDurationSlow` + `--uiEaseStandard`，`macGlass` 下 `html.themeTransitioning` 短暂承接实色底板）。
- **一级入口切换**：从触发按钮中心以 `clip-path: circle()` 揭开并错峰浮起 `data-rise` 元素；`macGlass` 下采用互补 `radial-gradient` 镂空保持全程通透。JS 动画统一读取 §9 token，不另写裸时长与裸曲线。

### 9.6 减弱动效

`prefers-reduced-motion: reduce` 时所有 `--uiDuration*`（含循环态、按下段与效果弹簧）与 `--uiGlow*` 时长置 `0`，取消位移、缩放、弹簧、光云渐显与铺开、漂移、呼吸与圆形揭开；JS 动画经 `reducedMotion()` 判断直接跳转终态。

## 10. 图标红线与四大产品品牌 Mark（D52）

### 10.1 全局禁止 Emoji 与 Tabler 线性图标

- **全局禁止 Emoji 红线**：所有按钮、菜单、卡片、徽章、提示条与空状态**严禁使用任何系统 Emoji 或杂乱 Unicode 图标**，统一使用 Tabler（`@tabler/icons-vue`）单色线性 SVG，颜色继承 `currentColor`（菜单默认 `textSecondary`，危险项 `dangerIcon`，按钮随文字）。图标按钮必须提供 `aria-label`；RTL 下镜像方向箭头、chevron、撤销/重做、返回与侧栏展开，媒体与品牌图标不镜像。

| 尺寸 | 描边 | 用于 |
|---|---|---|
| 14 | 1.75 | 菜单尾部 chevron / 对勾、12px 文字同行 |
| 16 | 1.75 | `xs 28` 与 `sm 32` 按钮、菜单行、节点标题栏 |
| 18 | 1.75 | 默认：`md 36` 按钮、画布独立胶囊图标按钮 |
| 20 | 1.75 | `lg 44` 按钮、悬浮按钮、移动端工具条 |
| 22 | 1.75 | `xl 56` 首屏点火按钮 |
| 40 / 48 | 1.25 | 空状态插图 |

### 10.2 四大产品品牌 Mark（双模式自适应，D52）

| 产品 | 图标形态 | 构造说明 |
|---|---|---|
| **Coda Bot** (`bot`) | **现有二次元圆形头像** | 复用 `apps/desktop/web/src/assets/codaAvatar.svg`（圆形裁切 `scale(1.4)`、`transform-origin: 38% 100%`、`--uiOnNodeSolid` 倾角 8° 双眼眨眼/张望，外圈 `1px --uiBorderDefault` 保障双主题轮廓清晰）；品牌线稿形象沿用 `logoMark.svg` |
| **Coda for Work** (`work`) | **重绘 `workMark`（节点工作流）** | 移除与 Harness 混淆的旧 `>` 终端符。圆角方块（`rx="6.5"`，`--uiTextPrimary` 实底），内嵌左上/右下双模块化画布节点块与贝塞尔流线弧（`--uiBgCanvas` 镂空），左下角以一枚 **Coda Blue `--uiBrand` 源节点圆点**水平接入输出节点 |
| **Coda Harness** (`harness`) | **新增 `harnessMark`** | 同规格圆角方块（`rx="6.5"`，`--uiTextPrimary` 实底），内嵌双斜杠代码核 `//`（`--uiBgCanvas` 镂空）与右下 **Coda Blue `--uiBrand` 执行光标块** |
| **Coda for Science** (`science`) | **新增 `scienceMark`** | 同规格圆角方块（`rx="6.5"`，`--uiTextPrimary` 实底），内嵌三顶点对称棱镜轨道（`--uiBgCanvas` 镂空）与中心 **Coda Blue `--uiBrand` 实证核心** |

## 11. 组件与产品界面规范

组件共同点：无阴影（滑钮与浮层除外）、无描边环、无底线、状态层统一、按下有真实的下沉与回弹；每个组件都给出浅、深两种模式。

### 11.1 按钮与图标按钮（对齐自有 `actionButton`，D44、D68）

| 尺寸 | 高 | 左右内边距 | 字号 / 字重 | 图标 / 间距 | 按下缩放 |
|---|---|---|---|---|---|
| xs | 28 | 12 | 13 / 500 | 16 / 6 | 0.96 |
| sm | 32 | 14 | 13 / 500 | 16 / 6 | 0.965 |
| **md（默认）** | **36** | 16 | 14 / 500 | 18 / 8 | 0.97 |
| lg | 44 | 20 | 15 / 500 | 20 / 8 | 0.975 |
| xl（首屏点火） | 56 | 28 | 17 / 500 | 22 / 10 | 0.98 |

图标按钮为同高的正圆（图标 16 / 16 / 18 / 20 / 22）。`actionButton` 的 `size` 与档位一一对应：未传或 `compact` = xs（工具栏与行尾的紧凑按钮）、`small` = sm、`medium` = md、`large` = lg、`xl` = xl；对话框、表单与独立文字按钮统一传 `medium`。`dense` 下 `small` 与 `medium` 各降一档（28 / 32），触控（≤ 640px）下 `medium` 升为 44。

| 变体 | 静止 | 悬停 | 按下 | 键盘聚焦（无外环） | 使用场景 |
|---|---|---|---|---|---|
| **ink**（常规主，D44） | `inkFill` + `textOnInk` | 叠 8% | `inkFillPressed` + 下沉 + 内阴影 | 叠 12% | 保存、确认、继续、新建、发送等高频常规主操作 |
| **brand**（点火） | `brandFill`（淡蓝）+ `textOnBrand` 深蓝字 | G1 微光，底色不变 | `brandFillPressed` + 下沉，微光收紧为 `--uiGlowG1Pressed` | G1 + 叠 12% | 运行 / 生成、官网下载、首次启用模块；每个区域只有一个 |
| **secondary** | `fillDefault` + `textPrimary` | 叠 8% | 叠 12% + 下沉 | 品牌色 16% 底板 | 次要操作 |
| **tonal**（新增） | `brandContainer` + `onBrandContainer` | 叠 8% | 叠 12% + 下沉 | 叠 12% | 需要带一点品牌色、又不该抢点火按钮的次要操作，每屏至多一处 |
| **ghost** | 透明 + `textSecondary` | 叠 8% + `textPrimary` | 叠 12% + 下沉 | 品牌色 16% 底板 | 工具栏、行尾操作、辅助入口 |
| **danger** | `dangerTint` + `dangerText` + `dangerIcon` | 叠 8% | 叠 12% + 下沉 | 叠 12% | 破坏性操作，必带 Tabler 图标、永不实心（D20） |
| **link** | `textPrimary` + 35% 下划线 | 下划线加深 | — | 品牌色 16% 底板 | 文内跳转 |

- **按下（D68）**：90ms 内下沉 `0.5px` 并缩到 0.96–0.98（尺寸越大缩得越少，边缘位移都约 1px），同时叠 12% 内容色，顶部出现 `1px` 内阴影，像按键压进面板；点火按钮的微光同时收紧。
- **松开**：Press 弹簧（ζ 0.5、k 1400）350ms 弹回，过冲约 0.5%，像带弹簧的键帽回位；圆角全程不变。
- **参数**：`transform: translateY(0.5px) scale(var(--ps))`；按下 `var(--uiDurationPress) var(--uiEaseStandard)`，松开 `var(--uiDurationSpringPress) var(--uiSpringPress)`；按下内阴影：墨色与点火 `--uiShadowPressStrong`（`inset 0 1px 2px` 黑 26%），其余 `--uiShadowPress`（10%，深色 40%）；`ink` 与 `brand` 按下时换成 Pressed 底色，不再叠 12% 状态层。触控设备上不做缩放（避免点按时布局抖动），状态层照常。
- 所有按钮均为胶囊、无 `border` / `outline`。移动端按钮点击区域 `≥ 44×44`（紧凑按钮经 `::before` 扩展热区）；禁用态 `opacity: 0.4; cursor: not-allowed`，移除状态层。

### 11.2 独立式工具条与一级入口导航轨

- **画布独立胶囊**：高 `44`、内边距 `4`、圆角 `full`、材质 `--uiMaterialGlass`、阴影 `--uiShadowFloat`、胶囊间间距 `8`、每块最多 5 个 36px ghost 图标按钮（图标 18），当前工具用 `fillStrong`；核心单一操作可为独立 44px 圆形点火按钮。画布布局：左上工作区菜单、底部居中工具、左下缩放（− 100% +，数字最小宽 48）、右下小地图；选区工具条悬浮于包围盒上方 `12px`。
- **左侧垂直居中竖向悬浮一级入口导航轨（`modeSwitch`，D56）**：固定悬浮在视口左侧垂直居中（`left: max(var(--uiSpace16), env(safe-area-inset-left))`、`top: 50%; transform: translateY(-50%)`、`z-index: var(--uiZModeSwitch)`），竖向单列圆角 `full` 玻璃轨（宽 `52px`、内边距 `6`、圆角 `26`，材质 `--uiMaterialGlass` + `--uiShadowFloat`）；顺序自上而下固定 `Coda → Work → Harness → Science`（按可用模块显示），统一使用 §10.2 四大产品 Mark（Mark 仍是现有圆角方 logo，只是放进圆形指示块里，图形不改）。
  - **指示块**：`40×40` 圆形 `fillStrong`，沿 Y 轴用 `--uiSpringBouncy` 滑动，到位时约 1.4% 轻微过冲（减弱动效下直接切换）。
  - **悬停与聚焦**：悬停为同尺寸圆形 `fillSubtle`；键盘聚焦为圆形品牌色 16% 底板，不加外环；按下图标缩到 0.9，松开用 Press 弹簧弹回。
  - **提示**：悬停或键盘聚焦时右侧 `12px` 处出现反色 Tooltip，含模块名与快捷键；触控 / 窄屏下点击热区 `≥ 44×44`。
  - 组件在 `:root` 维护 `--modeSwitchRailOffset`（无可用模块或独立 App 时为 `0px`）。各家族产品（Work / Harness / Science）保持全幅铺满视口，不在左侧额外切出整条占位竖条或底板，由悬浮导航轨与左下角用户按钮浮于内容之上，仅在各页面内容区按 `--modeSwitchRailOffset` 避让可交互元素。

### 11.3 浮动菜单、下拉、对话框、Toast 与双栏工作窗（D26、D53、D67）

| 组件 | 规格 |
|---|---|
| 菜单 / 下拉容器 | `--uiGlassMenu` + `--uiShadowFloat`，无描边，圆角 `lg 24`，内边距 `6`（四边），**纵向 Flex 且 `gap: 2px`（`--uiSpace2`）**；宽 200–320；距触发器 `6`，距视口 `≥ 12`；从触发点 `scale(0.96 → 1)` + 淡入（Gentle），退出只淡出 |
| 菜单行与防粘连规范 | 高 `36`，圆角 `18`（与容器同心，正好是胶囊），左右内边距 `--uiMenuItemPaddingX (12)`；结构 `[Tabler 图标 16][10][文字 14/20 单行省略][≥ 16][尾部]`；**相邻行之间固定保留 `2px` 间隙**；**菜单行本体严禁加外投影** |
| 行状态与单激活互斥 | **同一菜单 / 下拉容器内，鼠标悬停与键盘焦点共享唯一激活项（互斥），同一时刻至多一行呈现 `fillDefault` 高亮**；当前选中项字重 `600` + 尾部墨色对勾（`--uiAccent`）；危险项激活 `dangerTint` + `dangerIcon`；禁用 `textDisabled` 无悬停；尾部快捷键 `12/16 textTertiary`（激活行内提亮至 `textSecondary`），子菜单 chevron 14 |
| 分割线与分组标题 | 分割线 `1px borderSubtle`，左右内缩 `12`、上下 `4`；分组标题高 `28`，`12/16 textTertiary` |
| 子菜单 / 下拉面板 / 键盘 | 子菜单水平重叠 `-6`、悬停 `120ms` 展开；下拉最大高 `320` 内部滚动；方向键移动、Enter 执行、Esc 逐级关闭、首字母跳转 |
| 轻量对话框与确认框（保留竖卡，D26） | 宽 `300–360`，`bgElevated` + `--uiShadowModal`，圆角 `xl 28`，四边内边距 `24`，最高 `85vh`；顶部居中 `48` 圆形徽章（图标 24，按语义用对应 Tint + Icon）+ 居中标题 `--uiFontTitle`（ROND 30）+ 标题到正文 `12` + 正文到按钮 `20`；按钮竖排全宽高 `44`，主操作在上（普通确认 `ink`、危险确认淡底 `danger`、核心启用 `brand`） |
| 中等表单 / 编辑 / 详情工作弹窗（`.workDialog`） | 宽 `420–640`，`bgElevated` + `--uiShadowModal`，圆角 `xl 28`，四边内边距 `24`，最高 `85vh`；顶部左对齐紧凑头（可选 `32×32` 语义圆形徽章 + 标题 `--uiFontTitle` + 可选副标题，右上 `32px` 关闭钮，头部与正文无分隔线、留白 `16px`）；正文独立滚动；桌面底栏横排右对齐 `36px` 按钮（可经 `.workDialogFooterStart` 左置导出 / 卸载 / 测试连接 / 恢复默认等辅助或危险操作） |
| 复杂工作窗（桌面双栏，D53） | 设置中心、协作空间设置、Zotero / 信源导入、全文检索等高信息密度窗口，桌面采用 `720–860px`（`min(860px, 100vw - 48px)`）× `min(640px, 85vh)` 非对称双栏，圆角 `xl 28`：左 `188px` 轻底导览（`fillSubtle` + 右隔 `1px borderSubtle`，导览行高 `36`、圆角 `full`、行间 `gap: 2px`，**选中态只切换 `fillDefault` 底板 + `textPrimary 600`，左侧严禁加竖条**），右 `bgElevated` 独立滚动 |
| Toast（D67） | 反色面 `--uiInverseSurface` + `--uiInverseText` + `--uiShadowFloat`，最小高 `48`，圆角 `lg 24`，内边距 `12 16`，文字 `14/20`，状态图标随文字色，可点击正文与关闭钮的状态层也取文字色，操作文字 `--uiInverseBrand`；**错误与警告保留各自淡底**（`dangerTint` / `warningTint`），不进反色面，红色只出现在危险里；弹入走 Playful，位置沿用现有通知位；归档通知（`archiveToast`）是独立动效组件，不套用本行 |
| Tooltip（D67） | 反色面，无阴影，圆角 `sm 8`，`12/16 500`，内边距 `6 10`，默认延迟 400ms 出现（`showAfter` 可覆盖） |
| 宽幅例外 | 浏览器面板、3D 场景编辑器、全景查看器、全屏预览与全屏编辑保留 `wideDialog` / `fullscreen` |
| 移动端（≤ 640px，D13、D27） | 菜单行高 `44`（行间 `2px`）；所有对话框与工作窗转为底部弹层（全宽、上沿圆角 `24`、顶部 `4×36` 拖拽条、适配 `env(safe-area-inset-bottom)`），双栏导览折回顶部横向胶囊切换 |

### 11.4 输入、表单控件与面板（D8、D64、D66、D69）

| 组件 | 规格 |
|---|---|
| 单行输入框 / 选择器触发器 | 高 `28 (small)` / `32 (dense)` / `36 (默认)` / `44 (large / 触控)`，**圆角 `--uiRadiusControl (12px)`**（`dense` 用 `sm 8px`），左右内边距 `14`，无描边、无阴影、无底线。静止 `fillDefault`；悬停 `fillStrong`；**聚焦**：底板变为 `--uiInputFocusBg`（浅色更亮、深色抬一阶）+ 字段标签由 `textSecondary` 加深为 `textPrimary` + 光标 `--uiBrand`（输入框里唯一的蓝），过渡 140ms，不画指示条、外环、阴影或光；**错误**：`dangerTint` 底板（聚焦时仍保持）+ 下方 `12/16 dangerText` 说明与 Tabler 警示图标；始终带可见标签或占位符。文字 `14/20`，占位 `textTertiary`；触控设备 `16` |
| 多行输入框 | 圆角 `md 16`，内边距 `10 14`，最小高 `64`，状态同上 |
| 开关（形制保持现状） | 尺寸与动效保持现有 `toggleSwitch`：轨道 `36 × 20`（`small` `30 × 17`），内边距 `2`；关闭时轨道 `fillStrong` + `1.5px` `borderControl` 内描边、滑块缩到 0.75 并用 `borderControl` 色；开启时轨道 `--uiAccent`（浅色墨黑、深色近白）、滑块 `--uiOnAccent` 并滑到右端，位移走 Snappy；加载时滑块里转 8 辐条；只换颜色，不改形制 |
| 复选框 | `18 × 18`，圆角 `5`，未选 `2px` 内描边 `borderControl`；选中 `--uiAccent` 实底，`--uiOnAccent` 对勾以描边动画画出（200ms）；点击热区 `40` |
| 单选 | `18` 圆形，选中描边换 `--uiAccent`，中心 `8px` 圆点用 Bouncy 弹出。目前没有单选原语：成组单选用 `segmentedRadio`，零散的原生 `radio` / `checkbox` / `range` 统一 `accent-color: var(--uiAccent)` |
| 滑块（Apple 形制） | 轨道高 `4`、全圆角，已选段 `--uiAccent`、未选段 `fillStrong`；滑钮 `22px` 白色圆形（两种模式都是白），带 `--uiShadowKnob`；滑钮在轨道两端内收，不越出轨道；拖动跟手并略微变暗（`--uiKnobPressed`），不弹数值气泡，数值写在标签行右侧；键盘聚焦给滑钮垫一层品牌色 16% 圆形底板；离散档位在轨道下方画 `2 × 5` 刻度线（`textDisabled`），滑钮吸附走 Snappy，档名写在标签行右侧 |
| 进度条 | 高 `4`、全圆角，`--uiAccent` 填充 + `fillStrong` 空槽，无缝、无末端点；数值变化用 Gentle 推进；**不定进度**为 32% 宽的墨色段在槽内从左向右滑过（1.6s 一次）；节点卡内仍用 `3px` 内缩进度槽 |
| 转圈 | 8 根辐条逐格旋转（0.8s 一周，`steps(8)`），颜色 `textSecondary`，尺寸 16（按钮内）/ 20 / 28；统一用 `spinnerIcon`（画布节点包用同形制的 `nodeSpinner`），不再用 `IconLoader2` 匀速转圈 |
| 停靠面板 | `bgSurface`，面板间 `1px borderDefault`，无阴影；面板头高 `44`（`dense 36`，触控 `48`），标题 `--uiFontTitleSm` |
| 浮动面板 | `bgElevated`，圆角 `md 16`，阴影 `--uiShadowFloat`，距视口 `12` |
| 分段控件（≤ 5 项） | 高 `36`（`dense 32`，触控 `44`），`fillDefault` 底，内边距 `3`，圆角 `full`，选中滑块 `--uiSegIndicator`（浅白 / 深 `#383B41`），无阴影；滑块位移与宽度走 Snappy |
| Chip | 高 `32`（`dense 28`，触控 `40`），胶囊；选中换 `fillStrong` 底 + 主文字，对勾从 0 宽展开（Snappy），文字不跳动 |
| 下划线标签页 / 停靠标签 | 标签页高 `40`、`14/500`，激活 `textPrimary` + `3px` 圆头 `--uiAccent` 指示条，宽度等于文字，沿底边滑动（Snappy）；停靠标签高 `32`，关闭图标 14 仅悬停与激活显示 |

### 11.5 卡片、画布节点与连线

| 部位 | 规格 |
|---|---|
| 卡片 | `bgSurface` / `bgNode`，圆角 `md 16`，内边距 `16`（`dense 12`），无阴影无描边；同级间距 `12`，标题到卡片 `16`；可点击卡片悬停上浮 `3px`（Bouncy）并叠 3% 内容色，不加阴影（D34 例外保留但收敛） |
| 画布节点 | 默认宽 `224`，最小宽 `160`；`bgNode`，无描边、无阴影，统一圆角 `md 16`；被拖起时临时加 `--uiShadowFloat` |
| 标题栏 | 高 `40`，左右内边距 `10 / 8`，`[编号徽章][8][Tabler 类型图标 16 textSecondary][标题 13/20 500 单行省略][28 ghost 操作按钮]`（悬停显示，触控常驻） |
| 内容区 | 内边距 `4 12 12`，字号 `13/20`；内部控件用 `28` 尺寸；内嵌媒体内缩 `4`、圆角同心 `12` |
| 状态 | 悬停只显操作钮；选中换 `--uiNodeSelected` + 实底徽章；**运行中在内容区顶部内缩 `3px` 圆角胶囊进度槽（严禁贴卡片顶沿细线）**；错误换 `dangerIcon` 与 `dangerText`；禁用内容区不透明度 `0.5` |
| 远景降级 / 画布底 / 框选 | 缩放 `< 0.4` 只渲染徽章与标题；画布底 `bgCanvas` 叠 `1px` `--uiCanvasDot` 点阵（间距 `20`）；框选填 `--uiBrand` 6% + `1px --uiBrand` 选区边 |

### 11.6 Coda 对话界面

Coda 是 Coda Bot 本体，在严格遵守本规范色彩、统一 `16px` 卡片圆角、零 Emoji 与双模式约束的前提下保留实体陪伴温度（实现位于 `apps/desktop/web/src/components/bot/` 与 `components/agent/conversation/`）：

- **页面结构**：对话区宽 `min(100%, 820px)` 居中、正文 `15/24`；底部卡牌栏左右 `mask-image` 渐隐、卡牌 `76×96`（`≤ 760px` 为 `62×80`）圆角统一 `md 16`、`bgElevated`（零阴影零棱线）、头像 `40`（窄屏 `32`）、分组牌 135° / 展开 90° 渐变改为 `oklch` 混色、展开用 `OutExpo` / 收起用 `InOut`（`--uiDurationFold`）。
- **悬浮按钮（用户菜单、版本更新，D25 保留）**：左下角 `44` 圆形（用户菜单固定距底 `16`，有更新时在其上方显示 `--uiBrand` 云下载图标按钮），`--uiMaterialGlass` + `--uiShadowFloat`，图标 `20`，距视口 `16` 并适配安全区；**悬停保持 `fillDefault + scale(1.08)`，按下 `scale(0.94)`**；一级入口胶囊独立位于左侧垂直居中（§11.2、D56）。
- **报错通知、昨日用量胶囊、打印口与小票（D38–D39）**：沿用 v1.2 完整交互与尺寸——右上角独立玻璃胶囊（`--uiZNotification`）；小票宽 `320` 固定白纸 `.uiPaperSurface`、`mono 12/16`、`tabular-nums`、四段 `OutExpo` 出纸 + Web Audio 现场合成走纸/撕纸音效、撕下 `--uiSpringPlayful` FLIP 居中 + 分享图（含线稿圆形 `logoMark` 与字符画底纹）；反馈弹窗提交缩卡并滑出。
- **消息与输入区**：主人消息右对齐 `fillDefault`、Coda 回复左对齐 `fillSubtle`，气泡圆角 `md 16`、尾角 `6`（主人右下、Coda 左上）（多段回复按语义分段拆分为多条连续气泡逐句弹出，同轮气泡间距 `8px`，群聊配左侧 28 头像且首泡显示成员名）；代码块禁 sticky 工具栏；输入框上方左侧状态进度行（`botProgress.vue` + `pixelStatusIcon.vue`）左右分别与输入框行内最靠边控件对齐，使用 5 组 5×5 像素矩阵状态动画（思考 / 搜索 / 编写 / 运行 / 询问，浅深色双套 5 阶色板）+ 左向右扫光状态短语且不露出思考链内容，其他对话流的思考态使用 §9.4 思考光点；主动停止显示 `role="status"`「已停止生成」；工具调用行居中 `full` 胶囊，详情块 `fillSubtle` 圆角 `md 16`；内嵌授权/规划/打开 Work 卡统一 `md 16`（每卡最多一主钮）。底部输入浮岛 `bgElevated`（`macGlass` 下通透玻璃），圆角 `xl 28`，最大宽 `720`、单行高 `56`、最高 `50vh`，光云未亮时带 `--uiShadowFloat`，AI 回复中按 §9.4 亮起 G2 光云并卸下阴影；发送按钮为 **`ink` 圆形主按钮**（`32`，回复中变为停止键），模型选择为 `fillSubtle` 胶囊，语音输入整条换 `brandContainer`；实色模式下输入区不透明盖住消息流，`macGlass` 下消息列表底部 `18px` `mask-image` 渐隐。
- **状态例外（D25）**：卡牌悬停上浮 6 展开牌背、当前会话上浮 14 + `--uiShadowFloat` + 底部 16×4 `--uiAccent` 指示条；多选/拖放目标用 `2px --uiBrand` 选区环；头像沿用 `codaAvatar.svg` 与 10 款内置形象（圆形裁切 + 眨眼张望）。

### 11.7 设置面板版式

在 §11.3 双栏工作窗右侧内容区延续「两层为止、不叠卡中卡」版式，共用类 `.settingSubTitle`、`.settingBlock`、`.settingRow`（`.clickable`）、`.settingRowText`、`.settingRowTitle`、`.settingRowDesc`、`.settingRowControl`、`.settingTag` 由全局样式提供：
- 左侧导览按三组区分主次：顶部主区（通用 / 账号 / 模型供应商 / 个性化）、中部弱标题「能力与扩展」（模块 / 插件与 MCP / 设备与工具）、底部沉底「关于」；
- 右侧不重复展示左侧菜单大标题：多子项分类直接在顶栏左侧放置极简下划线 Tab（高 `36px`，激活项底部 `2px --uiBrand` 指示条与顶栏底线平齐），单页分类顶栏仅保留右上角关闭按钮，不再使用自动折叠小节；
- 设置行（`.settingRow`）与块级设置项（`.settingBlock`）最小高 `48`、上下 `12`、相邻项之间一律以 `1px borderSubtle` 细线分隔，模块与自定义供应商列表同步采用细线行列表而非再叠底板卡片；控件统一 `36` 默认尺寸；
- **账号页 Token 活跃度热力图**（`panels/tokenUsageActivity.vue`）：仅在「设置 → 账号」展示（桌面双栏与移动端子页，不挂入紧凑登录弹窗），`md 16` 圆角石墨底板（深色主题下更深一档）配 Coda Blue 5 阶渐亮方块矩阵（空格 `#24262B`，950 → 800 → 600 → 300，最高档带淡蓝微光；W4 由 Ember 暖色板改来）（53 周 × 7 天，周一/周三/周五纵轴与月份横轴、右下「少—多」图例及单实例悬浮详情卡），严格以 Token 消耗量越高越明亮映射（共享/接力远端无权限时静默隐藏）。

### 11.8 Work 首页与协作空间（`/work`、`/workspace`）

实现位于 `packages/workbench/src/home/` 与 `packages/workbench/src/collab/`：
- **Work 首页（`/work`）**：沿用 v1.2 四角悬浮按钮（`.floatButton` 保留 `scale(1.08)`）、直接承接 `--uiBgApp` 纯色/通透底面（字符潮汐背景已于 2026-12-10 全面下线）、零项目雕塑居中创建条（使用重绘后的 `workMark`）与瀑布流「排列」/ 指针跟随「幻灯片」双视图（D32–D35）；顶部玻璃切换胶囊（画布工程 / 协作空间）统一采用 `--uiShadowFloat`；画布项目卡片与协作空间卡片均采用 `bgNode`、统一圆角 `md 16`、零阴影、间距 `16`、悬停上浮 `3` 走 `--uiSpringBouncy`；协作空间轨道顶栏收敛为刷新图标钮 + `secondary`「新建 / 接入」+ `brand`「AI 向导建云空间」三动作，空间删除钮悬停/聚焦显现（触控常驻）；原全局素材库与首页侧栏已于 2026-12-08 移除，改由画布左上菜单的按工程「库」面板取代。
- **协作空间（`/workspace`）**：整屏统一继承根部 `--uiBgApp`（与 Bot / Science 一致，`macGlass` 下通透衔接左侧专用切换轨）；左侧导航采用 `md 16` 圆角 `bgSurface` 悬浮停靠面板卡（默认 `248px`，支持 `208–360px` 隐形 `12px` 列宽拖拽手柄与折叠展开，无生硬竖线与底部横线，导览行 `36px`、`gap: 2px`、纯底板高亮、零噪音 `0` 徽章；`≤ 960px` 退化为侧滑抽屉）；右侧主区取消独立空行工具栏，由各模块页唯一单行顶栏右侧统一承接 `Work Agent` 与侧栏展开按钮；全模块淘汰原生 `<select>`（改用 `dropdownMenu` 胶囊/软矩形触发器与分段控件），TODO 看板采用三列自适应均分（零横向滚动条）与列内就地快速连录，在线文档与调研报告正文采用居中限宽 `780px` + `--uiFontProse` 排版，运维知识库采用可折叠高级筛选与 `--uiDiff*` 审稿 Diff，双栏空间设置与冲突弹窗内嵌区使用 `fillSubtle` 避免 `bgElevated` 深色层级倒挂。

### 11.9 官网

实现位于 `apps/site/`（`codabot.app`），沿用 v1.2 §11.9 全部布局规则（D36–D37：展示字号 `--uiFontHero` / `--uiFontSection`、首屏下载主线与品牌线稿形象、交流群固定白底二维码），颜色、字体（`Google Sans + MiSans`）与深色（石墨）经 `@coda/tokens` 与客户端完全对齐，大标题句号用 `--uiBrand`，下载与运行按钮独占 `--uiBrandFill`。

### 11.10 设置引导

实现位于 `apps/desktop/shell/src/macSplash.rs` 与 `apps/desktop/web/src/components/setupGuide/`，全程保持居于**真实路由页面之上**的**八步同级原生毛玻璃悬浮弹窗**形态（禁用伪造底面、多余细线与无意义圆球/泡泡装饰，全部控件与导航统一 `-webkit-user-select: none; user-select: none`）：
- **原生毛玻璃窗体框架（`.guideWindow`）**：使用 `--uiMaterialGlass` 配合 `backdrop-filter: blur(28px) saturate(180%)` 与 `--uiShadowModal`，与 `.modeSwitch` 保持一致的半透模糊质感；窗顶与窗底不加多余分隔细线，仅以克制留白区分层次——窗顶仅置简洁英文眉题与右侧「跳过引导」（末页隐藏），**不放多余数字序号**；窗底集成「返回」、8 步交互圆点与 `--uiInkFill` 主按钮「继续 / 进入 Coda」（符合 D44）；
- **逐页聚光灯高光 + 真实只读示例内容（`?guidePreview=1`）**：
  - **01 欢迎与模块装配（`wideSplit`，`880px`）**：叠在真实 `/coda` 上，聚光灯高光框选左侧垂直居中 `.modeSwitch` 一级入口胶囊，支持对 Work / Harness / Science 执行下载、删除与开启/关闭；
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
| 密度档与间距 | 页面根启用 `data-density="dense"`（控件 `28px`、输入圆角 `sm 8px`、顶栏高 `44px`）。**标题栏与下方内容/卡片之间不加分隔细线，统一留白 `16px`；同级卡片间距 `12px`；外层底板圆角统一 `16px`**。**页面外边距四边统一 `12px`（D70）**：顶边只在窗口按钮会压到内容区时让出标题带（Windows `--windowControlsTop 48`：`36` 按钮带之下再留 `12` 外边距，避免各栏右上角的放大、收起等按钮紧贴最大化与关闭按钮误触，Harness、Science、News、协作空间与它们的窄屏抽屉统一按这条线起排；macOS 没有一级入口导航轨时 `--windowInsetTop`，导航轨在时红黄绿按钮落在导航轨一列上方，不占工作区）；左/中栏顶栏为 `44px` 无上内边距，右栏在共用底板内退让 `6px` 边距后顶栏收为 `36px`（`dense` 面板头，按钮中线贴齐左/中顶栏）；顶栏空白处兼作窗口拖动区（Windows 仍只用顶部标题带，窄屏抽屉不用）；宿主挂在页面之上的全局拖动带（高 `--windowInsetTop`）会压住顶栏、吞掉点击，Harness 处在前台时由 `.harnessDragRegion` 让全局拖动带退场并改用页面自带、高度等于顶边外边距的那条，切往其他一级入口留在后台时随 `.harnessDragRegion` 卸载立即恢复全局拖动带 |
| 三栏编程工作区与空态 | 整屏继承 `--uiBgApp`（`macGlass` 下直接透出原生液态玻璃；原 Work 内嵌覆盖层已于 2026-12-08 移除），内容按 `--modeSwitchRailOffset` 避让；空态居中展示 `harnessMark (48px)` + 定位短句 + `ink` 主按钮「打开项目文件夹」+ 最近工程单列快捷行（高 `36`、等宽缩短路径），与工作区同一套外边距：左侧 `44` 顶栏 + 居中引导，右侧远程侧边栏为同形制悬浮卡。打开工程后呈现三栏分区工作台（D71），**左右侧边栏缩放展开按钮（`IconLayoutSidebar` / `IconLayoutSidebarRight`）始终固定在工作区最左侧与最右侧**（不随侧栏收放、中右互换或右栏放大位移，外侧各栏顶栏按贴边状态自动预留内边距，窄屏抽屉内保留同款收起按钮）：<br>• **左栏（工程与会话，默认 `248px`，可拖拽 `200–400px`）**：**无底色卡片、直接承接页面基底**（浅/深画布或 `macGlass` 原生液态玻璃；窄屏侧滑抽屉保持 `bgSurface`），顶栏已移除最左侧退出返回按钮，最左侧为固定左栏开关预留位置，依次排布品牌头、搜索筛选与刷新；下方为新建对话（与工程行同网格的行按钮，不用整条墨色胶囊）、多工程分组（活跃工程置顶展开历史会话与子 Agent，运行中会话显示 §9.4 Coda Blue 思考光点，不做本地文件树；还没发过消息的新对话不加占位条目，由所在工程行以 `--uiFillDefault` 底色显示为选中，发出第一条后才出现会话条目），底部设置不加分隔线；<br>• **中栏与右栏共用底板（`.workspacePlate`）**：整块 `md 16` `bgSurface` 圆角底板（零阴影）同时包裹中栏对话舞台与右栏分割面；<br>• **中栏（编程对话，最小宽 `≥ 360px`）**：直接铺于共用 `bgSurface` 底板上，配无底线 `44px` 单行顶栏（对话标题双击重命名、子 Agent 弹层、三段内核切换条 `[ Coda | Antigravity 标志 | Claude Code 标志 ]`（`fillDefault` 轨 + `segIndicator` 滑块）、可点击 Git 分支/变更胶囊与「远程」快捷切换按钮——未在远程面时点击打开远程面，已在远程面时再点切回本地检视面；右栏收放统一交给工作区最右侧固定按钮），满宽挂载宿主 `agent` 或外置内核视图，使滚动区域（含左右侧留空）覆盖整个中栏且滚动条贴近中栏右缘，内部消息流以 `min(100%, 880px)` 居中阅读列排版，空对话欢迎语在消息区垂直居中；<br>• **右栏（代码与变更检视，默认 `440px`，可拖拽 `320–780px`）**：位于共用底板内，上/外/下保留 `6px` 边距，**自带 `12px`（`--uiRadiusControl`）圆角分割底板并带轻微明度区隔**（使用语义 Token `--uiBgSplitPlate`：浅色在 `bgSurface` 上叠 4% → `#F6F6F6`，深色叠 3.5% → `#1E1F23`，10-bit / 广色域下走 OKLCH 264° 浮点叠层、`macGlass` 下保持半透叠层；窄屏抽屉保持 `bgSurface`）；分两个面、各用各的 `36px`（窄屏与空态保持 `44px`）顶栏、互不混排（D70）：检视面的下划线 Tab 栏承载「文件」（目录浏览 + 多标签带行号 CAS 文本编辑与媒体预览，代码编辑区用 `bgNode` + `sm 8` 圆角）、「变更」（Git 状态筛选 + 行/词级高亮 Diff，Diff 卡用 `bgNode` + `sm 8` 圆角）与「记忆」（`memoryPanel`），宽幅 `≥ 620px` 或放大态自动切为左右分栏；远程面（已移除预览开关、默认开放）顶栏左为「终端 / 文件」切换，右为主机选择（连接状态点在选择框内）、延迟、端口转发与「⋯」，下方会话横条与终端，同步状态条贴底。两面顶栏最右是同一组面板动作（放大态「唤出对话」、放大 / 还原、中右互换），桌面停靠按贴边状态为最右侧固定开关预留间距，窄屏抽屉另带右栏收起按钮；<br>• 三栏间 `12px` 隐形拖拽手柄（悬停 `3×36px` 胶囊、双击复位、键盘微调与 `localStorage` 记忆），支持中右在共用底板内互换、右栏一键放大（`Cmd/Ctrl+Shift+M`）并在共用底板右侧滑出保活对话抽屉；`≤ 1100px` 退化为带 `--uiScrim` 的左右侧滑抽屉 |
| 对话与执行时间线 | 居中阅读列宽 `min(100%, 880px)`；连续工具调用收束为可展开执行时间线，左侧 `1.5px borderDefault` 竖轨串联步骤，尾部 `tabular-nums` 展示耗时与增删行数。**思考、单个工具调用、时间线标题与步骤共用一种行（内置内核、Antigravity 与远程 Claude Code 一致，抽取于 `packages/harness/src/rows/`），默认全部折叠不自动展开（点击后再展开）**：高 `30`、无底板，悬停 `fillSubtle`、键盘聚焦 `focusPlate`；左侧 14px 图标位（`textTertiary`，运行中换成 §9.4 品牌色 6px 光点，失败用 `dangerIcon`），工具名 `500` 字重不超过行宽 40%，目标摘要等宽 `12px`、`textTertiary`、单行省略（完整内容放悬停提示），尾部依次为增删行数、耗时、状态与旋转 90° 的展开箭头且整组不换行；成功不写「已完成」，只有等待确认、失败与中断才标出。展开内容挂在图标中线的竖轨上；思考正文用正文字体 `13/20`、`textSecondary`，正在输出时标题扫光 |
| 代码 Diff 块 | 会话中栏内嵌 Diff 容器采用 `fillSubtle`（零阴影、圆角 `md 16`，头部叠加 `fillSubtle` 区隔）；右栏 Git 变更检视卡在分割底板上采用 `bgNode`（零阴影、圆角 `sm 8`）；正文使用 §2.4 双模式 `--uiDiffAdd*` / `--uiDiffDel*` 与 `--uiFontMono`（`tabular-nums slashed-zero`） |
| 终端输出块 | 底板采用 `--uiTerminalBg`（浅 `#F0F1F4` / 深 `#0D0E11`），圆角 `md 16`，最大高 `280px` 内部滚动，退出码 `0` 用 `successTint`、非零用 `dangerTint` |
| 远程终端（xterm） | 底板 `--uiTerminalBg`、前景与光标 `--uiTextPrimary`，选区取 `--uiBrand`（xterm 按 30% 叠加，浅深两色都清楚可见）；浅色模式换用对浅色底板不低于 4.5:1 的 ANSI 16 色（终端内容色，取值见 `packages/harness/src/remote/terminalTheme.ts`，灰阶参照文字色、红绿黄蓝参照语义文字色）并开启 xterm 最低对比度 4.5，深色模式保持 xterm 默认色板 |
| 输入区 | 底部居中收起式悬浮浮岛：未聚焦且无草稿时收敛为紧凑单条胶囊（`max-width: 440px`、高 `42px`、圆角 `21px`），每次从其他页面切入 Harness 时光云整层渐显（§9.4），底部与两侧常驻 G2 光云（顶部无光、无硬描线、无描边光环；静息 × 0.84，悬停与聚焦 500ms 渐变到满档，AI 回复中满档外扩为最亮状态），按 `5s` 平静呼吸节律明暗，右侧常驻 `ink` 发送/停止钮；点击、敲空格或有内容时以顺滑缓动展开至 `max-width: 660px`（圆角 `xl 28`）显露单行底栏（左下 `+` 功能弹层按钮［收纳添加附件 / `@` 引用上下文 / `/` 调用技能］紧邻模型选择框，窄宽度时模型框自动收敛为 `28px` 图标并在悬停/点击时浮层展开选模，始终保持单行不折行；右下依次为思考滑块［按模型显示］/上下文用量圆环/权限模式盾牌钮/语音钮/发送钮）且延续底部与两侧呼吸光云，输入区高度随文本自动伸缩并封顶 `164px` 内部滚动 |

### 11.12 Coda for Science 界面规范（D51，双模式）

面向科研工作者的学术工作台（`packages/science/`），追求编辑部手稿质感与清晰认知层级：

| 部位 | 规格 |
|---|---|
| 论文工作区入口（减噪） | 左置 `scienceMark` + 标题，右侧收敛为 **`ink` 主按钮「新建论文工作区」** 与「打开已有工作区」次要钮；Zotero 只读状态与信源收件箱收敛为紧凑轻胶囊条，取消大面积常驻说明横幅；最近论文工作区卡片统一 `md 16` 圆角、间距 `12px`、零阴影，指标改纯文字分隔 |
| 三栏学术工作区 | 整屏统一继承根部 `bgApp`（与 Bot 一致，`macGlass` 下直接透出原生液态玻璃不额外叠底），三栏底板结构对齐 Harness（D71），**左右侧边栏缩放展开按钮（`IconLayoutSidebar` / `IconLayoutSidebarRight`）同样始终固定在工作区最左侧与最右侧**（不随侧栏收放、中右互换或右栏放大位移，外侧各栏顶栏按贴边状态自动预留内边距，窄屏抽屉内保留同款收起按钮）：<br>• **左栏（默认 `248px`，可拖拽调宽 `200–420px`）**：桌面态**无底色卡片、直接承接页面基底**（浅/深画布或 `macGlass` 原生玻璃；窄屏侧滑抽屉保持 `bgSurface`），顶栏最左侧为固定左栏开关预留位置，「返回论文工作区入口」按钮紧随其后，右侧为工作区标题与刷新，去原始目录路径噪音并支持两行标题；<br>• **中栏与右栏共用底板（`.workspacePlate`）**：整块 `md 16` `bgSurface` 圆角底板（零阴影）同时包裹中栏对话流与右栏检视面；<br>• **中栏（最小宽度 `≥ 360px`）**：直接铺于共用 `bgSurface` 底板上，保持限宽 `760px` 阅读列（上下 `14px` 滚动渐隐）、单模型回复卡与输入框正上方 `md 16` 情境化五态单色矢量状态条（`24×24` `textPrimary` 线性图标按思考推演/文献检索翻阅/图表像素扫描/信源与圆桌地球自转/流式文本输出自动切换，配流光状态文案、步数耗时与圆桌 `@席位` 快捷胶囊）及席位配置条均改用 `fillSubtle` 拉开一层明度，底部玻璃浮岛输入区聚焦保持 Float 阴影、AI 回复亮起 G2 光云时以不透明叠加 `fillSubtle`（`macGlass` 下 `--uiGlassMenu`）卸下阴影保持轮廓；<br>• **右栏（默认 `440px`，可拖拽调宽 `320–760px`）**：位于共用底板内，上/外/下保留 `6px` 边距并**自带 `12px`（`--uiRadiusControl`）圆角分割底板与轻微明度区分**（使用语义 Token `--uiBgSplitPlate`，含 10-bit OKLCH 264° 浮点与 `macGlass` 半透叠层；窄屏抽屉保持 `bgSurface`），桌面停靠态面板头收为 `36px` 贴齐左/中顶栏，内嵌文稿工具栏、大纲轨与图表底栏透明融入分割底板；顶部分段精简为「文献 / 文稿 / 图表 / 审校 / 记忆」短标签，文献头收敛为标题 + 单行元信息 + 阅读模式/翻页/可折叠「工具」抽屉（已解析默认收起、未解析或 OCR 中自动展开，OCR 动作改用 `ink`/`secondary` 不滥用品牌色）；<br>• 三栏间以 `12px` 透明呼吸间距承载隐形列宽拖拽手柄（悬停/拖拽时居中浮现 `3×36px` 圆角胶囊指示，支持双击复位、方向键/`Home` 键盘微调与 `localStorage` 记忆，拖拽期间屏蔽内嵌 PDF/`iframe` 指针抢占），支持中右在共用底板内互换、右栏一键放大并在共用底板右侧滑出保活对话抽屉；`≤ 1100px` 左右栏退化为带 `--uiScrim` 的侧滑抽屉 |
| 学术阅读排版 | 论文摘要、知识卡、右栏 Markdown 阅读与圆桌收束正文采用 `--uiFontProse (15/25)`，主标题与引用导语使用 **`--uiFontSerif`** |
| 异构多模型圆桌（严禁标题细线与卡片顶线） | **标题栏与下方席位卡之间不加横线，留白 `16px`；所有卡片圆角统一 `16px`、卡片间距 `12px`、严禁任何卡片顶沿细线；中栏会话左侧垂直居中配备与 Bot 同源的对话定位刻度条（自左向右驼峰伸长、右侧气泡预览）**：<br>1. **并发盲答（默认折叠卡片 + 弹窗查看）**：2–4 席位默认折叠为紧凑可点击 `fillSubtle` 摘要卡（悬停 `fillDefault`、3 行预览 + 节点色 `@席位` 徽章 + 卡内 `3px` 进度槽），点击以 `modalDialog` 弹窗展开查看完整回复并支持弹窗内一键切换席位/互评/收束/续答；<br>2. **匿名互评表决**：横向比例分布条（赞成 `success` / 保留 `warning` / 反对 `danger`）+ 单行评审列表，点击弹窗查看完整评议；<br>3. **主持结构化收束**：默认折叠为高一级表面 `bgElevated` 摘要卡（展示共识/分歧/待查证计数与 3 行摘要，配 `ink`「沉淀为知识卡」按钮），点击弹窗查看完整结构化共识/分歧表与收束正文；<br>4. **会话表格**：采用自然列宽 + 横向滚动（不压成超长窄条），右上角功能按钮在表格范围内粘性固定于右上角，点击展开以居中弹窗（`xl 28` + `--uiScrim`）展示而非最大化全屏 |
| 右栏检视与绘图留痕 | 顶部轻量下划线标签页（文献对照 / 知识卡 / 图表留痕）；PDF 与 OCR 分页对照区清晰页码锚点；图表留痕时间轴用等宽 `tabular-nums slashed-zero` 展示 SHA-256 指纹与版本号，脚本 diff 复用 §2.4 `--uiDiff*` |

## 12. 交互状态（统一状态层，纯净无外框，D15、D63）

**不画光学焦点环、不画 `outline`、不加 `border`、不用 `box-shadow` 模拟外框环**。全局只写 `:focus-visible`，`:focus:not(:focus-visible)` 不显示任何焦点样式；禁止 `outline: none` 而不给底板替代。

状态不再各自挑选填充 token，而是在当前底色上叠一层「内容色」：墨色按钮上叠的是白，次要按钮上叠的是墨，同一条规则在任何底色上深浅一致。

| Token | 值 | 状态 |
|---|---|---|
| `--uiStateHover` | 8% | 悬停 |
| `--uiStateFocus` | 12% | 键盘聚焦（有色实底控件：ink / brand / tonal / danger） |
| `--uiStatePressed` | 12% | 按下（同时下沉与缩放，§11.1） |
| `--uiStateDrag` | 16% | 拖拽中 |

- **实现**：组件根 `isolation: isolate`，`::after` 铺满并继承圆角，`background: currentColor; opacity: var(--uiStateHover)`，过渡 140ms。
- **中性控件的键盘聚焦**（secondary、ghost、link、菜单外的导览项、导航轨）：品牌色 16% 底板（§2.3），不加外环；与悬停的灰色状态层区分。
- **选中不是状态层**：列表与菜单用 `fillSubtle` + 字重 `600`（+ 墨色对勾）；侧栏导览用 `fillDefault` + 字重 `600`（无左侧竖条）；切换按钮与 Chip 用 `fillStrong` 底 + 主文字。
- **单激活**：菜单、下拉与导览列表中悬停与键盘焦点共享唯一激活行（D53 保留）。
- **输入框**：悬停 `fillStrong`；聚焦 `--uiInputFocusBg` + 标签加深 + `--uiBrand` 光标（§11.4）；错误 `dangerTint` + 下方说明与 Tabler 图标。
- **禁用**：`opacity: 0.4; cursor: not-allowed`，移除状态层；菜单行禁用为 `textDisabled` 无悬停。
- **加载**：图标位换 8 辐条转圈（> 300ms 显示），锁宽，`aria-busy="true"`；菜单行尾部转圈。

按钮、菜单行、下拉项、开关、复选、滑块、分段选择、状态标签、提示气泡、表单标签、设置导览与设置行文字等控件文字统一 `-webkit-user-select: none; user-select: none`（WebKit 内核 WebView 需带前缀），避免点按或拖动时误选；正文、输入框、代码块与对话内容保持可选。

## 13. 密度与移动端

| 组件 | `dense`（Harness） | 默认 | 触控 ≤ 640px |
|---|---|---|---|
| 按钮、输入框、选择器、图标按钮 | 32（`small` / `compact` 28） | 36 | 44 |
| 菜单行 | 32 | 36 | 44 |
| 分段控件 | 32 | 36 | 44 |
| Chip | 28 | 32 | 40 |
| 顶栏 | 44 | 52 | 56 |
| 面板头 | 36 | 44 | 48 |
| 控件字号 | 13 | 14 | 16 |

- **双受控密度档**：`default`（缺省）用于 Coda Bot、Work、Science 与官网；`dense`（紧凑工作档，D50）仅用于 **Coda Harness** 及画布节点属性检视区，输入圆角 `sm 8`。`dense` 是「各降一档」：默认 36 的控件降为 32，`small` 32 降为 28，最小 28；Harness 常规按钮用 `small`，所以落在 28。原语用 `[data-density="dense"] .<组件>` 后代选择器实现（不要写成 `:global([data-density="dense"]) .<组件>`，Vue scoped 编译会把后半截丢掉，规则落到容器本身）；Harness 根节点基准字号为 `12/16`。尺寸 token 为 `--uiControlDense 28` / `--uiControlSm 32` / `--uiControlMd 36` / `--uiControlLg 44` / `--uiControlXl 56`；`--uiFontScale`（85–125%）负责整体缩放。
- 卡片内边距 `16`（`dense 12`）、对话框内边距 `24`、菜单容器内边距 `6`、浮层距视口 `≥ 12`、导航轨距视口 `16`。
- **移动端（≤ 640px，三端统一）**：点击区域 `≥ 44`、画布胶囊高 `48`；菜单行高 `44`（容器内边距 `6`、行间 `2px`）；所有对话框与工作窗转为底部弹层；触控设备（`pointer: coarse`）操作按钮常驻不依赖悬停。

### 13.1 共用前端的竖屏布局

沿用 v1.2 §13.1 全部规则：桌面是业务主线，窄屏由 CSS 断点与 `lib/viewport.ts` 驱动；Coda 输入区窄屏重排并保持软键盘贴底、会话不卸载；模型参数共用底部弹层；文件与编辑器使用 Dockview 最大化组切换。

### 13.2 Android 卡牌舞台（MVP，2026-12-07）

Android 不再有独立的列表 / 详情 / 创作多页导航，改为一屏卡牌舞台（`components/mobile/mobileStage.vue`，决策见 `docs/mobileCodaDesign.md`）：

- **顶栏**：左设置圆钮（登录后为品牌实底 + 账号首字）、中间会话名 + 运行位置胶囊（`24px` 高、`fillSubtle` 底，前置 `7px` 状态点：接力品牌色、本地直连墨色、离线 `uiDangerIcon`、本机空心描点）、右新建圆钮；圆钮 `44×44`、`uiBgElevated`，无阴影。
- **当前会话**：占满顶栏与卡牌带之间，消息列表与桌面共用；已打开的会话保持挂载。
- **辉光输入浮岛**：`56px` 单行高、`--uiRadiusXl` 圆角、`uiBgElevated` 实体层盖在 G2 光云之上（光云常驻，§9.4）；左侧模型圆钮，右侧附件、上下文用量与发送，没有麦克风按钮，占位文字提示「按住说话」并单行省略。
- **语音胶囊**：长按输入框 450ms，浮岛以 Slow + OutExpo 收窄到 `184px` 胶囊，实体层叠一层 `uiBrandTint`，15 根 `3×26` 品牌色声纹条随音量伸缩，整个胶囊 `scale(1 + 音量 × 0.06)`、光云 `scale(1 + 音量 × 0.2, 1 + 音量 × 0.6)`（以底边为原点）。上方 `uiBgElevated` 气泡显示提示与实时文字（超长时保留末尾）；两侧是 `44px` 的取消 / 转文字圆形目标，拖过 72px 时目标转为墨色实底（`uiInkFill`）并震动一次。减弱动效时胶囊不缩放、声纹不动画。
- **卡牌带**：复用桌面卡牌（≤ 760px 档 `62×80`），横向滚动吸附到中央，首尾留半屏空白，两侧 18% 渐隐；当前牌抬起并带底部指示条，触屏不因残留悬停抬起；分组展开后成员底下铺组内头像色淡渐变（55%），首尾圆角。软键盘打开时卡牌带以 Slow + OutExpo 收起；语音胶囊进行中淡到 30%。
- **浮窗**：设置从底部滑到状态栏下方（上沿 `uiRadiusLg`、顶部 `4×36` 拖拽条），卡牌操作、新建、移到分组等用共用底部弹层（D13）。
- 沿用：图片预览磨砂暗层、`-webkit-backdrop-filter` 前置书写、`codaNative.haptic` 系统触感（换牌经过中央 `tap`、长按与进入语音 `long`）、桌面专属组件按需加载；色彩与字体继承 v3.0 冷中性 / 石墨 / Coda Blue 体系（聊天用户气泡用 `--uiInkFill` + `--uiTextOnInk`，或 `--uiBrandFill` + `--uiTextOnBrand`）。

## 14. 无障碍与 RTL

- **对比度**：文字 `≥ 4.50`、大字与控件本体边界 `≥ 3.00`（WCAG 2.x 硬底线），并用 APCA (Lc) 复核深色护眼阅读体验。
- **焦点与已知取舍**：键盘焦点只用底板变化满足 WCAG 2.4.7（AA），不满足 2.4.13（AAA）与部分无描边控件的 1.4.11（已接受，D15）；输入框始终带可见标签或占位符，节点选中另加实底编号徽章。
- **语义与 RTL**：颜色从不单独表达信息（节点编号、危险必带 Tabler 图标、有效/无效连线实/虚线区分）；纯图标按钮必带 `aria-label`；错误提示 `role="alert"` / `aria-live="polite"`，流式正文不逐字播报；RTL 一律使用逻辑属性，画布、代码、URL 与节点编号保持 LTR；严格遵守 `prefers-reduced-motion` 与 `prefers-reduced-transparency`。
- **光与动效**：辉光只作补充状态提示，必须同时有文字或图标状态；减弱动效、减弱透明度与强制配色模式下按 §9.4 降级。

## 15. Token 真值、自有 UI 原语与三端同步

### 15.1 命名与单一真值包 `@coda/tokens`（D12、D14、D54）

- 格式 `--ui` + 类别 + 角色 + 状态（`lowerCamelCase`）；原始色板只存在于 token 文件，组件只引用语义 token。
- 主题切换：`:root` 为浅色值，`html.dark` 覆盖为石墨深色值（官网另支持 `:root[data-theme="dark"]` 与 `prefers-color-scheme: dark`）。
- 零运行时依赖包 `packages/tokens`（`@coda/tokens`）已抽离落地，导出共享 `tokens.css`、`autoDark.css` 与纯 TS 常量 `index.ts`，由 `apps/desktop/web` 与 `apps/site` 直接引用，彻底根治多端人工复制漂移（D54）。

### 15.2 自有 UI 原语清单（第一标准，位于 `apps/desktop/web/src/components/ui/`）

桌面、独立 App、Work、Harness、Science 新界面统一消费以下自有原语，不再新增 Element Plus 依赖：
- **行动与导航**：`actionButton`、`segmentedRadio`、`dropdownMenu` / `dropdownItem` / `dropdownSubmenu`、`tooltipHint`
- **数据录入**：`textInput`、`numberInput`、`selectBox` / `selectGroup` / `selectOption`、`checkBox`、`toggleSwitch`、`rangeSlider`、`formField`
- **浮层与反馈**：`modalDialog`、`confirmDialog`、`popoverPanel`、`popConfirm`、`toast`（含归档动效 `archiveToast`）、`inlineAlert`、`statusTag`、`dotBadge`、`progressBar`、`spinnerIcon`、`loadingMask`、`disclosureSection`、`imagePreview`
- **辉光（§9.4）**：`glowField`（G2 光云，含切入渐显；宿主负责层级与盖在光上的卡片实体层）、`thinkingOrb`（思考光点）、`glowBloom.ts` 的 `playGlowBloom(host, origin)`（G3 绽放），二者共用 `glowBreath.ts` 的呼吸节律与暂停逻辑
- **共用样式**：`_interaction.scss` 提供统一状态层 mixin（§12），只供原语内部 `@use`
- **模块包取原语**：Harness、Science、Work 不直接依赖桌面前端，原语经宿主组件桥（`HarnessHost.components`、`ScienceHostComponents`、`WorkbenchHost.components`）传入，在模板里用 `<component :is>`；画布节点包拿不到宿主原语，转圈用 `@coda/nodes-scaffold/runtime` 导出的 `nodeSpinner`
- **scoped 样式写祖先条件**：写成普通后代选择器 `html.dark .x`，不要写 `:global(html.dark) .x`——Vue 会把后者整条编译成 `html.dark`，规则落到根元素上

### 15.3 遗留 Element Plus 兼容映射（仅保留给历史组件与 `@form-create/element-ui`）

| `--el-*` | `--ui*` |
|---|---|
| `--el-bg-color` / `-page` / `-overlay` | `bgSurface` / `bgCanvas` / `bgElevated` |
| `--el-text-color-primary` / `-regular` / `-secondary` / `-placeholder` / `-disabled` | `textPrimary` / `textPrimary` / `textSecondary` / `textTertiary` / `textDisabled` |
| `--el-border-color` / `-light` / `-lighter` / `-extra-light` / `-dark` / `-darker` | `borderDefault` / `borderSubtle` ×3 / `borderControl` ×2（输入、按钮、弹出层边框全清为 none） |
| `--el-fill-color` / `-light` / `-lighter` / `-extra-light` / `-dark` / `-darker` / `-blank` | `fillDefault` / `fillSubtle` ×3 / `fillStrong` ×2 / `bgSurface` |
| `--el-color-primary` | `brandText`（点火 primary 覆盖为 `brandFill` + `textOnBrand`；复选框 / 单选 / 开关 / 滑块 / 标签页指示条按 D69 覆盖为 `accent`） |
| `--el-color-primary-light-8` / `-light-9` / `-dark-2` | `brandContainer`（旧名 `brandTintStrong`） / `brandTint` / `brandFillPressed` |
| `--el-color-danger` | `dangerText`（danger 按钮覆盖为淡底） |
| `--el-color-success` / `-warning` / `-info` | 对应 `Icon` 色（提示条用 `Tint + Text + Icon`） |
| `--el-border-radius-small` / `-base` / `-round` | `radiusSm` / `radiusControl` / `radiusFull`（卡片 `md 16`、浮层 `lg 24`、对话框 `xl 28`） |
| `--el-box-shadow` / `-light` / `-lighter` / `-dark` | `shadowFloat` / `shadowFloat` / 无 / `shadowModal`（v2.0 的 `shadowMenu` / `shadowNode` / `shadowDialog` 已在 W4 删除） |
| `--el-font-family` / `--el-font-size-*` | `--uiFontSans` / 字号 token |
| `--el-mask-color` | `materialGlass`；`.el-overlay` 背景为 `scrim` |

### 15.4 TDesign

已彻底移除（D11），不再引入。

### 15.5 官网（`apps/site`）

- 只用原生语义 HTML 元素与展示样式，不引入任何第三方 UI 组件库，直接引用 `@coda/tokens` 完整语义 token（D14、D54），组件样式禁止裸色值、裸圆角、裸阴影，严格零 Emoji。

## 16. 决策记录

| # | 决策 | 结论 |
|---|---|---|
| D1 | 品牌色起点 | v1.0 确立红色品牌体系取代墨色与 `#409EFF`（v2.0 由 D55 升级为 Flexoki 油墨红）（v3.0 由 D58 换为 Coda Blue） |
| D2 | 用户自定义主色 | 取消，删除主题色色块与取色器 |
| D3 | 圆角滑杆 | 删除，圆角严格受控，不提供用户调节 |
| D4 | 节点色数量 | 12 色 OKLCH，避开红色区 |
| D5 | 复制、剪切粘贴的编号 | 一律取新编号，号码永不复用，撤销删除恢复原编号 |
| D6 | 连线颜色 | 跟随源节点中间调 |
| D7 | 节点选中 | 节点色选中底板 + 实底徽章 |
| D8 | 输入框 | 无描边 `fillDefault` 底板 + 常驻标签，聚焦时抬起 |
| D9 | 字号 | 常规控件 13 / 阅读正文 14（v2.0 新增学术阅读 `prose 15`）（v3.0 由 D62 上调为控件 14 / 正文 15） |
| D10 | 早期系统字体约束 | v1.0–v1.2 使用系统字体不打包 Web 字体（v2.0 由 D45 演进为 `Google Sans` + `MiSans` + 学术衬线） |
| D11 | TDesign | 直接移除，不分阶段 |
| D12 | token 命名 | `--uiCamelCase` |
| D13 | 移动端对话框 | 底部弹层 |
| D14 | 轻量前端 token | 全端共用同一套语义 token（v2.0 由 D54 收敛至 `@coda/tokens`） |
| D15 | 键盘焦点（**v2.0 保留**） | 纯无外框，只改底板，不加光学焦点环与外描边 |
| D16 | 选中徽章 | 中间调实底 + `#18181B` 字 |
| D17 | 菜单行高 | 34（v2.0 补充相邻行 `2px` 呼吸间距与单激活互斥）（v3.0 菜单行高 36） |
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
| D40 | （已下线）字符潮汐背景 | v1.2 曾取消 8 个调参滑杆改用固定参数；2026-12-10 全面下线并移除客户端与官网全部字符潮汐代码与设计 |
| D41 | 早期深色底色与定位条刻度 | 定位条刻度 `--uiTickIdle` / `--uiTickActive` 保留；深色底由 D43 升级至 Flexoki Black |
| D42 | 设置引导 | macOS 原生四周渐隐毛玻璃启动字标 + 真实界面高亮引导（现已演进为 §11.10 八步同级毛玻璃悬浮弹窗）+ 墨色继续键 + 品牌模块启用键 |
| **D43** | 微暖纸白、Flexoki Black 暗底、光学棱线与纯净去线 | 浅色 `#F7F6F4`、深色 Flexoki Black `#100F0F`（BG）/ `#1C1B1A`（950 面板与卡片）/ `#282726`（900 浮层）/ `#CECDC3`（200 护眼正文）；双模式引入 `0.5px` `--uiSurfaceRim`；混色改 `oklch`；**严禁卡片顶沿细线与标题栏下方的装饰分隔细线**（v3.0 色值与棱线由 D57、D60 取代，纯净去线规则保留） |
| **D44** | Ink / Brand 双轨主操作 | 常规高频主操作用墨色实底 `--uiInkFill`（浅 `#191816` / 深 `#CECDC3`），油墨红 `#AF3029` 专留核心点火动作并加 `--uiBrandRim`（v3.0 点火色换为 Coda Blue，见 D58、D69） |
| **D45** | Google Sans + MiSans + 学术衬线 | 西文/数字用 `Google Sans / Google Sans Flex`（SIL OFL 1.1 免费商用），中文用 `MiSans`（免费商用，关于页署名、严禁修改字形文件），学术衬线 `--uiFontSerif` 保持；补齐光学负字距与 `prose 15/25` |
| **D46** | 全站卡片统一 12px 与输入软矩形 | **全局所有卡片严格统一 `12px`（`--uiRadiusMd`）**；表单单行输入与选择器用 `10px`（`dense 8px`），行动按钮与导航保持 `full` 胶囊；统一标题→卡片 `16px`、卡片↔卡片 `12px` 间距（v3.0 由 D61 取代，标题→卡片 16 / 卡片↔卡片 12 间距保留） |
| **D47** | 三档物理 `linear()` 弹簧与 AI 微脉冲 | Snappy / Gentle / Playful 三档真实阻尼弹簧取代 10% 过冲贝塞尔；思考态改油墨红 6px 呼吸微脉冲 + 流式尾行渐显；收编 View Transitions API；**继续保留 D25 悬浮按钮 `scale(1.08)`**（v3.0 由 D65、D66 取代） |
| **D48** | （已废弃）光学焦点环提案 | v2.0 定稿审阅决定不采用外环，全面维持 **D15 纯底板无外框键盘焦点** |
| **D49** | `macGlass` 双态材质正式入规范 | 区分通透控制浮岛（`--uiMaterialGlass`）、高不透明磨砂菜单（`--uiGlassMenu` 92%）与恒定实色重阅读窗口（设置/文献/Diff），双模式完整映射 |
| **D50** | Coda Harness 紧凑密度与 Diff 语义色 | 开放受控 `dense 28px` 密度档，新增浅/深双模式 `--uiDiffAdd*` / `--uiDiffDel*`、`--uiTerminalBg` 与执行时间线规范（§11.11） |
| **D51** | Coda for Science 学术界面与无顶线圆桌 | 入口减噪；长文引入 `--uiFontProse` 与 `--uiFontSerif`；圆桌席位复用 12 色徽章（无卡片顶线）、紧凑互评条与 900/Elevated 主持收束卡（§11.12） |
| **D52** | 全局禁止 Emoji 与四大产品图标体系 | 全局严禁 Emoji，全用 Tabler 单色线性 SVG；Coda Bot 沿用 `codaAvatar.svg` 二次元圆形头像，重绘 `workMark`（双节点贝塞尔流弧），新增 `harnessMark` / `scienceMark` 及滑动共享胶囊 |
| **D53** | 双栏复杂工作窗与菜单防粘连规范 | 复杂工作窗解绑为桌面 `720–860px` 左导览双栏，**选中态仅换底板不加左侧竖条**；菜单、下拉与导览列表相邻行统一留 **`2px` 间距**、**单激活高亮互斥**、选项行零外投影 |
| **D54** | `@coda/tokens` 单一真值与自有原语定标 | 抽离共享 token 包根治三端漂移；`components/ui/` 定为第一标准，Element Plus 降为兼容层 |
| **D55** | Flexoki 沉稳油墨红 50–900 体系 | 以 Flexoki Red 50–900（Light 600 `#AF3029` / Dark 400 `#D14D41` / Dark 文字 300 `#E8705F`）统一品牌与危险色源，品牌可实心点火，危险严守淡底 + Tabler 图标永不实心（v3.0 由 D58 取代：红色只保留为危险色） |
| **D56** | 左侧垂直居中竖向悬浮一级入口胶囊 | 将一级入口胶囊 `modeSwitch` 置为视口左侧垂直居中竖向单列玻璃胶囊（宽 44px、四大产品 Mark + 右侧提示 + Y 轴 `--uiSpringSnappy` 共享滑动高亮），直接悬浮在各全幅页面之上（不切整条左轨底板），页面内容按 `--modeSwitchRailOffset` 避让 |
| **D57** | 冷中性去黄 | 中性色改 OKLCH 264°、C ≤ 0.016：浅 `#F4F6F8` / 白，深石墨 `#0D0E11` / `#17181C` / `#1F2125`（叠加 `#282A2F`），深色正文 `#E7E9EE`（取代 D43 色值） |
| **D58** | Coda Blue | 品牌色由油墨红换为淡蓝：OKLCH 245° 十一阶，本色 400 `#86C5FA` 作两模式点火填充，配深蓝字 `#0B233B`（8.64）；浅图形 `#2F8ADC`、浅文字 `#246EB7`、深图形与文字 `#86C5FA`；新增 `brandContainer`；信息色并入品牌；红色只代表危险（取代 D55） |
| **D59** | 辉光以 Harness 光云为起点改良 | 光只有 Coda Blue：G0 静、G1 点火微光、G2 输入浮岛下的五团光云（三轴独立漂移、5s 呼吸并随吸气鼓起、随机相位与呼吸抖动、强弱 500ms 渐变、AI 回复中满档外扩、切入时整层渐显、不播入场动画）、G3 一次性绽放；每视口最多一处光云；不用描边光环与多色光谱 |
| **D60** | 色调代替阴影 | 控件、卡片、输入框零阴影零棱线；阴影只剩 Float、Modal 与滑钮 Knob；深色浮层加 `1px` 7% 白细边（取代 D43 棱线与 D21 阴影取值） |
| **D61** | 圆角梯度，形状不变形 | 控件 12 / 卡片 16 / 浮层 24 / 对话框 28；按钮与 Chip 始终是胶囊，图标按钮、切换按钮与一级导航始终是圆，按下与选中都不改圆角（取代 D46 的卡片统一 12） |
| **D62** | 可变字体与字号上调 | 标题启用 ROND 轴（50 / 40 / 30 / 20），正文 15/24，控件 14/20，标题阶梯 15 / 18 / 24 / 36，等宽改 Google Sans Code 13/20，默认控件 36（演进 D9、D45） |
| **D63** | 统一状态层 | 悬停 8% / 聚焦 12% / 按下 12% / 拖拽 16% 叠内容色；中性控件聚焦用品牌色 16% 底板，不加外环（D15 保留） |
| **D64** | 输入聚焦：底板与标签 | 聚焦时底板变亮一阶、字段标签由 `textSecondary` 加深为 `textPrimary`、光标 `uiBrand`；不加底线、外环、阴影与光；错误只用 `dangerTint` 底板与下方提示文字（取代 2026-12-03 输入聚焦修订） |
| **D65** | 五档空间弹簧 + 效果弹簧 | Snappy 180 / Gentle 370 / Bouncy 430 / Playful 370 / Press 350（ζ 0.5、k 1400，专给按键松开回弹）+ Effects 230；按下段 90ms 不用弹簧（取代 D47 参数） |
| **D66** | 思考光点与 Apple 式滑块、进度 | 思考用 8px Coda Blue 光点 + 呼吸光云 + 文字扫光；滑块 4px 细轨 + 22px 白色滑钮，进度 4px 无缝，不定进度为滑过的墨色段，转圈为 8 根辐条（取代 D47 油墨红微脉冲） |
| **D67** | 反色 Toast 与 Tooltip | Toast、Tooltip 改为 `uiInverseSurface`，操作文字 `uiInverseBrand` |
| **D68** | 按下质感 | 按下 90ms 内下沉 `0.5px`、缩到 0.96–0.98、叠 12% 内容色并出现顶部 1px 内阴影；松开用 Press 弹簧回弹，过冲约 0.5%；点火按钮按下时微光收紧 |
| **D69** | 品牌色只给点火、光与记号 | 新增 `uiAccent`（墨色）承担开关、复选、单选、滑块、进度、标签页指示条与菜单对勾，开关形制保持现状；选中 Chip 与切换按钮用 `fillStrong`；链接改为主文字 + 下划线；Coda Blue 只留给点火按钮、辉光、光标、未读点、产品 Mark 与焦点底板；细化 D44 墨 / 品牌色双轨 |
| **D70** | Harness 外边距与右栏双面 | 页面外边距四边统一 `12`，顶边只为窗口按钮让出标题带；三栏顶栏 `44`、无上内边距、首行同线，空白处兼作拖动区；右栏分检视面与远程面，各自顶栏，由中栏顶栏两个面板开关切换与收起，远程不再占检视 Tab（§11.11） |
| **D71** | Harness 与 Science 三栏底板重排 | 桌面左栏取消卡片底色、直接承接 `--uiBgApp` / `macGlass`；中栏与右栏共用一张 `md 16` `bgSurface` 圆角底板（`.workspacePlate`）；右栏在共用底板内留 `6px` 边距并自带 `12px` 圆角分割底板，以轻微明度区隔（`--uiBgSplitPlate`）与中栏分层，顶栏收为 `36px` 贴齐左/中顶栏（§11.11、§11.12） |
| **D72** | 中性底板 10-bit / 广色域浮点色深与 `--uiBgSplitPlate` | 将右栏内嵌分割底板抽离为共享语义 Token `--uiBgSplitPlate`；在 `@supports (color: oklch(0.5 0 0))` + `@media (min-color: 10), (color-gamut: p3), (dynamic-range: high)` 下将中性底板、填充与 `macGlass` 半透底板渐进升级为 OKLCH 264° 浮点精度（8-bit 回退值保持完全一致），`macChrome.rs` 原生底层色膜同步使用 Display P3 浮点色值与 `RGBA16Float` `CALayer`（§2.1、§7.2） |

## 17. 实施现状与落地记录

### 现有实现位置

| 项目 | 位置 |
|---|---|
| 语义 Token 单一真值包（`@coda/tokens`） | `packages/tokens/src/{tokens.css,autoDark.css,index.ts}` |
| 桌面壳层、macGlass 与全局版式 / EP 兼容映射 | `apps/desktop/web/src/assets/{main.scss,elementCompat.scss}` |
| 原生壳层色值镜像 | `apps/desktop/shell/src/{macChrome.rs,macSplash.rs,winChrome.js}`、`apps/desktop/web/index.html` 启动底色、`apps/site/src/{,en/}index.html` 的 `theme-color` |
| 自有 UI 原语（31 个组件 + 状态层 mixin） | `apps/desktop/web/src/components/ui/` |
| 官网专有样式扩展 | `apps/site/src/styles/tokens.css` |
| 节点底座（内缩 3px 进度槽）与画布编号 | `packages/nodeScaffold/src/nodeSkeleton.vue`、`packages/workbench/src/workspace/panels/canvas/index.vue` |
| 左侧垂直居中竖向一级入口、四大产品 Mark 与头像 | `apps/desktop/web/src/components/bot/{modeSwitch,botAvatar,workMark,harnessMark,scienceMark}.vue`、`src/assets/codaAvatar.svg` |
| 光云（G2）、思考光点与 G3 绽放 | `apps/desktop/web/src/components/ui/glowField.vue`、`thinkingOrb.vue`、`glowBloom.ts`、`glowBreath.ts`；宿主为 `agent/conversation/messageInput.vue`（Harness、Coda 与 Android 常驻输入浮岛）、Harness `acp/acpConversation.vue` 与 `cc/ccConversation.vue`（共享 `rows/composerStyle.scss` / `composerExpand.ts`）、Science `centerStage/composerBox.vue` |
| Work、Harness 与 Science 前端包 | `packages/workbench/src/`、`packages/harness/src/`、`packages/science/src/` |

### v3.0 分波落地

| 波次 | 范围 | 状态 |
|---|---|---|
| **W1 Token 换值** | `packages/tokens`：冷中性、Coda Blue、墨色强调 `uiAccent`、品牌 container、反色面、辉光浓度与参数、两档阴影与滑钮、圆角梯度、字号与 ROND、控件尺寸、五档弹簧 + 效果弹簧、状态层；旧 token 置为兼容别名；`index.ts` 的 `uiMotion` / `uiBrandHex` 同步；原生壳层与镜像色值同步（`macChrome.rs` 原生色膜、`macSplash.rs` 启动字标与光晕、`winChrome.js` 回退色、启动底色、官网 `theme-color`、`main.scss` 的 `macGlass` 与减弱透明度覆写、终端回退色、画布连线自定义色默认值）；Science 编辑器选区菜单「提交」按钮由硬编码白字改为 `ink` | **已完成**（2026-12-06） |
| **W2 自有原语** | `components/ui/` 原语：`actionButton` 五档尺寸（xs 28 / sm 32 / md 36 / lg 44 / xl 56）与 `tonal` 变体、按下质感（下沉、缩放、顶部内阴影、Press 弹簧回弹）、统一状态层（`_interaction.scss`）、点火按钮 G1 微光；输入框 / 数值 / 选择器 36 高、聚焦只换底板、表单标签聚焦加深；开关（形制不变）、复选（18、描边对勾）、滑块（Apple 形制、`--uiShadowKnob`、刻度线）、进度（4px、32% 不定段）改用 `uiAccent`；新增 8 辐条 `spinnerIcon`；Toast 与 Tooltip 反色面；分段控件 `uiSegIndicator`；菜单与下拉行 36 高胶囊、选中 600 + 墨色对勾；浮层 Float、对话框 28 圆角 + 24 内边距 + Modal；菜单与弹出层 `scale(0.96)` + Gentle 入场。另修正原语 `dense` 规则的选择器错误（此前整条规则落到 Harness 根节点上，控件从未真正变紧凑），Harness 根节点显式声明原本实际生效的 `12/16` 基准字号；Science 内联复选 / 开关、零散原生 `checkbox` / `radio` / `range` 的 `accent-color`、遗留 EP 复选 / 单选 / 开关 / 滑块 / 标签页指示条改用 `uiAccent`；深色遮罩与媒体上的文字由 `uiTextOnBrand` 改为固定白（W1 换色后会变成深蓝看不清）。思考强度滑块与归档通知的自有动效不改 | **已完成**（2026-12-06） |
| **W3 辉光组件** | 新增共享 `glowField`：五团光云的位移 / 缩放 / 透明度三条独立往复动画并随机相位，`glowBreath.ts` 驱动 4.6–5.4s 随机抖动的呼吸并随吸气鼓起，静息 × `uiGlowRest`、悬停与聚焦 500ms 渐变到满档、AI 回复中外扩 `uiGlowLiveSpread`，亮起从底边中点铺开、熄灭 900ms 淡出；光彗沿宿主真实圆角轮廓顺时针绕行，十段余光，落地摊开，原本亮着时只鼓起一下；离屏、后台标签页与 `macLiveResizing` 暂停，减弱动效静止在静息强度，减弱透明度 / 强制配色关闭光云并让宿主回到 Float 阴影，不支持 `offset-path` 时改为从底边铺开。Harness 输入浮岛与 ACP 内核对话浮岛换用它（原双光团绕转与两份 5 团光云样式删除，卡片去掉兼容别名阴影），Coda 输入条与 Science 输入浮岛在 AI 回复中亮起。新增 `thinkingOrb` 取代 Coda、Science 单模型与圆桌的 6px 脉冲；新增 `playGlowBloom` G3 绽放，接在 Coda 任务规划全部完成与模块首次下载完成 | **已完成**（2026-12-06） |
| **W4 产品与清理** | codemod 清除 `uiSurfaceRim` / `uiGlassRim` / `uiShadowNode` / `uiBrandRim` / `uiInputFocusShadow` / `uiShadowMenu` / `uiShadowDialog` / `uiBrandTintStrong` / `uiBrandFillHover` / `uiInkFillHover` 引用后删除别名；收拢组件内残留的暖色硬编码（如 Token 活跃度热力图的 Ember 色板、Work 项目封面线稿、引导海报、思考滑块折射色）；Work、Harness、Science 与官网逐页走查；macOS / Windows / Android 实机浅深双模式验收 | **已完成**（2026-12-06，代码层；macOS / Windows / Android 实机浅深双模式验收转 §18）：别名清理（约 900 处引用按当前解析值等值替换——阴影列表去掉空阴影、空列表写 `none`，`uiShadowMenu` / `uiShadowDialog` / `uiBrandTintStrong` 改名为 `uiShadowFloat` / `uiShadowModal` / `uiBrandContainer`，两个悬停色展开为 `color-mix`；别名定义已从 `tokens.css` 删除）；暖色硬编码已收拢（Token 活跃度热力图改为石墨底 + Coda Blue 950 → 300 色阶、Work 项目封面线稿、引导海报、更新提示装饰图案改冷色，Harness 同步状态点改用 `uiWarningIcon` / `uiTextSecondary`，iOS 远程控制页的独立变量表换成 v3.0 取值并把点火字色改为深蓝）。思考强度滑块的折射色按用户要求保留原样；像素状态图示的五套状态色板、图像光照预设、头像肤色与 3D 人台木色属于内容色，不收拢；产品组件的 `IconLoader2` 匀速转圈（约 40 处）全部换成 8 辐条转圈，模块包经宿主组件桥取 `spinnerIcon`，画布节点用 `nodeSpinner`；修正 9 处从未生效的 `:global(祖先) .x` 写法（像素状态图示深色色板、Coda 卡牌栏在软键盘弹出时隐藏、设置里几处深色选中态、Harness / Science 的 macOS 拖拽缩放暂停过渡、Science 抽屉在 Windows 下避让标题栏）；代码走查第一轮：焦点外环改焦点底板（Science 选区菜单、引用菜单、Harness 目录树、引导页步骤点），Science 三处手绘描边输入框改为 textInput 式无描边底板，引用评论行去掉聚焦描边，跳转定位改品牌淡底，四处进度条与 Work 文档标签页指示条、五处分栏拖拽手柄改 `uiAccent`，引用标记与文档引用块改中性色，Markdown 链接（Coda 对话、Markdown 文档、文本节点、Lite 附件、Harness 同步对话框）改为主文字 + 35% 下划线，Science 稿件工具栏切换按钮选中改 `fillStrong`；Coda Workspace 对外公开页（只读文档 / 匿名调研表单与 404）由暖纸 + 赤陶色换成 v3.0 冷中性、墨色主按钮、无描边卡片与输入框，并补深色模式；代码走查第二轮：v2.0 遗留的 `uiBrandContainer` 焦点底（266 处）统一换成 `uiFocusPlate`，约 60 处选中 / 开启态由品牌淡底 + 品牌字改为规则 2 的中性语法（切换按钮、Chip、选项卡片 `fillStrong` + 主文字，列表选中 `fillSubtle` + 主文字，Git 评审文件列表按导览用 `fillDefault` + 600，键盘高亮 `fillDefault`，对勾、当前标记与引导步骤点用 `uiAccent`）。保留品牌色的：@提及标签与音乐节点「设为当前输出」（品牌强调淡底 / tonal）、「已固定」提示徽标、表格单元格与视频片段选区、3D 参考图选中框、引导插画、稿件 Diff 审阅标记，以及思考强度滑块与归档通知 |

**W4 之后的已知过渡状态**：兼容别名与 `IconLoader2` 转圈已清除；原语以外的产品组件仍有不少自绘按钮，已按统一状态层、焦点底板与选中语法对齐取值，未强制改用 `actionButton`；`components/ui/` 里只剩归档通知（`archiveToast`）保留自有样式。单选没有独立原语，零散单选沿用原生控件 + `accent-color`。iOS 远程控制页（`apps/desktop/shell/iosAssets/`）仍是独立变量表（已换成 v3.0 取值），未接入 `@coda/tokens`，改 token 时需同步。

## 18. 已知待补与后续项

以下为当前仍保留的后续资源与实测项：

| 项目 | 位置 | 说明 |
|---|---|---|
| Google Sans / MiSans 官方原版 WOFF2 自托管字形文件 | `packages/tokens/`（字体栈与 CSP `font-src 'self'`、关于页与 `thirdPartyNotices.txt` 署名均已就位） | 当前优先命中本机已装的 Google Sans / MiSans 并无缝回退系统原生字体；待引入未修改的官方原版 WOFF2 切片文件后即可在零本机字体环境下全端一致渲染 |
| Google Sans Code 字形文件 | `packages/tokens/` | 等宽栈已改为 Google Sans Code 起，当前依赖本机已装字体并回退 JetBrains Mono / 系统等宽；与 Google Sans / MiSans 一并待引入未修改的官方原版 WOFF2 |
| v3.0 W1–W4 实机视觉走查 | 全端（macOS `macGlass` / Windows / Android，浅深双模式） | W1–W4 只通过类型检查、样式编译与前端完整构建，尚未在浏览器与桌面 App 中目视验收新色值、控件尺寸、按下质感、反色 Toast、Harness 紧凑档，以及光云（深色光云强度、Coda 输入条下方透出的光是否压到卡牌栏、Science 浮岛亮起时的底色切换）、思考光点与 G3 绽放；W4 另需看 Token 活跃度热力图新色阶、选中态改中性后的辨识度（选中与悬停同为 `fillStrong` 的 Chip）、焦点底板在深色下的可见度、8 辐条转圈对齐、iOS 远程控制页与 Coda Workspace 公开页（含深色模式），以及修正后才生效的像素状态图示深色色板、软键盘弹出隐藏卡牌栏、Science 抽屉 Windows 避让；另需在构建安装的桌面 App 中看各模块左轨避让 |
| Android 卡牌舞台实机走查 | Android ARM64 真机（浅深双模式） | 本机舞台、卡牌带吸附、软键盘收起、语音胶囊三态、流式保活与浅深双模式已于 2026-12-09 在 Android 16 真机完成实测验收（`07894479`）；剩余「线上账号登录与主力机自动接力」待联机复验 |
