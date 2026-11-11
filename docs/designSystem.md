# Coda Bot 设计规范 v1.2

前端的唯一视觉依据。v1.1 在 v1.0（定稿，PDF 已归档至 `docs/archive/`）的基础上：改为可维护的 Markdown；路径与名称对齐 Coda Bot 现状；token 取值以仓库现行 token 文件为准；补上 v1.0 导出时缺失的决策表与实施部分；新增 Coda 对话界面与弹簧动效。v1.2 新增 Work 首页。

- **数值真值**：`apps/desktop/web/src/assets/main.scss`（完整 token、Element Plus 映射与全局覆盖）。`apps/sso/web/src/style.scss` 复制其中的语义 token 子集（§15.4）。本文与 token 文件不一致时，先确认哪边是有意修改，再同步另一边，不允许长期分叉。
- **改规范的方式**：先改本文，再改 token 文件与组件；改数值时同步写变更记录。对比度按 WCAG 2.x 相对亮度公式计算（sRGB → 线性 → `L = 0.2126R + 0.7152G + 0.0722B`，比值 `(L1 + 0.05) / (L2 + 0.05)`），半透明填充先按 alpha 合成到实际底色再算，保留两位小数。

## 变更记录

### v1.2（2026-11-06）

- **官网**：新增 §11.9 与 D36，适用范围加入 `apps/site`；语义 token 多一处副本（§15.4）。
- **官网重构（2026-11-11）**：首屏改为标题 + 下载按钮 + 品牌线稿形象，取消模式分屏、模式跳转与分区进入动效；主按钮增加首屏下载与“你的设备”一行（D37）。
- **Work 首页**：新增 §11.8。底部 Dock 与「项目」对话框取消，四角改为悬浮按钮；项目分幻灯片与排列两种展示；还没有项目时与 Coda 新建页同一版式（D32–D35）。
- **Work 标记**：模式标记从 `IconLayoutGrid` 改为自绘的 `workMark`，与 Coda 中性头像同样是实心色块（D33）。
- **悬浮按钮**：共用全局类 `.floatButton`；键盘焦点按 §12 改为 brandTintStrong 底板，不再画外框环。

### v1.1（2026-11-06）

- **形式**：PDF 转为本文，原 PDF 归档为 `docs/archive/designSystemV1.0.pdf`。v1.0 导出在 §15.2 处截断，§15.3 以后（含决策表与实施清单）没有进入 PDF；本文按 v1.0 变更记录重建决策表（§16），实施清单改写为实施现状（§17）。
- **名称与范围**：「TONE AGENT」改为 Coda Bot；适用范围从 `apps/web`、`cloudWeb` 改为 `apps/desktop/web`、`apps/sso/web` 与 `packages` 下的节点、插件组件（v1.1 当时还列有 `apps/lite/web`，该前端已删除，线上工作台由 `apps/desktop/web` 的 Web 模式提供）。删除「截至本版仍未改动仓库任何文件」等已过时的表述。
- **取值以代码为准**（D21）：阴影四档、输入框聚焦阴影改为 eNode（v1.0 写 e1，实现与 SSO 规则一直用 `--uiShadowNode`）、玻璃材质 alpha（浅 0.84 / 深 0.82）、浅色遮罩 `rgba(15,15,18,0.36)`、`--uiEaseEnter` / `--uiEaseExit` 曲线、字体栈顺序；补上深色语义色（§2.4）与节点选中底板（§3.1）的具体值。
- **新增 token**：字号 token `--uiFont*` / `--uiLine*` 与 `--uiFontScale`（D23）；层级 `--uiZPopover` 2050、`--uiZNotification` 2100（D24）；弹簧动效 `--uiDurationSpring`、`--uiEaseSpring` 与指数减速 `--uiEaseOutExpo`（D22）。
- **新增章节**：§9.3 弹簧与编排动效、§9.4 模式切换；§11.6 Coda 对话界面（含卡牌上浮与选区环例外，D25）；§16 决策记录；§17 实施现状；§18 已知偏差。
- **偏差裁决（2026-11-06）**：桌面端单行控件改胶囊、输入框聚焦抬起、下拉选中项改对勾、品牌色文字改 brandText、开关改 brand（改代码）；对话框标题到正文 12、移动端底部弹层 ≤ 640px，三端统一（改规范，D27）；浅色遮罩三端统一为 `rgba(15,15,18,0.36)`（D29）；弹簧曲线统一为 `cubic-bezier(0.34, 1.56, 0.64, 1)`（D28）；Coda 悬浮按钮悬停放大 1.08 保留（D25）。
- **弹窗改为竖向卡片**（D26、D30）：普通对话框与确认框为宽 300 的纵向排版卡片；工作窗用同一套卡片语言，宽 420 / 520 / 600；只有画布 / 视口类窗口保留宽幅（§11.3）。
- **减弱动效**：`prefers-reduced-motion: reduce` 时所有时长 token 置 0（v1.0 写的是保留 ≤ 140ms 淡入淡出，代码未实现，按代码改，见 §9.5）。

### v1.0（定稿）

D1–D20 全部定稿：品牌固定为 `#FF3D24` 体系，取消用户自定义主色和圆角滑杆；TDesign 直接移除；复制、剪切粘贴一律取新编号。v0.1–v0.3.1 的演进见归档 PDF。

## 0. 范围与约定

- **适用范围**：`apps/desktop/web`（桌面、安卓、设备互联、线上 Web 与跨端接力共用）、`apps/sso/web`，以及 `packages` 中带界面的 `nodeScaffold`、`nodeShared`、`nodes`、插件组件。两个前端共用同一套语义 token（D14）。官网 `apps/site` 同样遵守本规范，差异见 §11.9。
- **框架边界**：`apps/desktop/web` 与 `packages` 使用 Element Plus，经 §15.2 映射到 `--ui*` 并在全局覆盖中去掉外框；`apps/sso/web` 只用 Vue 3 与原生语义元素，不引入任何第三方 UI 组件库（§15.4）。
- **约定**：token 以 CSS 变量提供，前缀 `--ui`，名称 lowerCamelCase（D12）；组件只引用语义 token，原始色值只存在于 token 文件。
- **参照**：克制的中性界面；工具条与按钮采用独立胶囊；浮层排版参照参考图 P2（实测见 §11.3）。

## 1. 设计原则

1. **功能优先**：每个视觉元素都要说得出帮用户完成了什么，说不出就删掉。
2. **淡色为底，饱和色只表达意义**：界面几乎全是灰阶和淡底；饱和色只出现在品牌指示、连线、状态图标等承载意义的小面积元素上。
3. **不加框**：不画外框焦点环，不在框外叠框。组件靠底板、阴影和留白分层；唯一保留的线是停靠面板之间的分隔和菜单内的分割线。
4. **状态只改底板**：悬停、焦点、选中都只是底板的一级小变化，不改变尺寸，不加描边（例外只有 Coda 卡牌、Work 首页项目卡片与悬浮按钮，D25、D34）。
5. **独立而非合并**：工具条、菜单、按钮是一个个独立的胶囊或浮层；一组就是一块，不在一块里用竖线分隔。
6. **少即是一致**：圆角 3 档加 full、字号 8 档、字重 3 档、阴影 4 档、常规动效 4 档，内部间距四边相等，不新增临时值。
7. **深浅色同等对待**：每个 token 同时给出浅色和深色的值，并在两种主题下计算对比度。
8. **性能就是体验**：动画只动 `transform`、`opacity`（模式切换另允许 `clip-path`，§9.4）；画布节点不做阴影或尺寸动画，缩放到远景时降级渲染。

## 2. 颜色系统

### 2.1 中性色：背景与填充

| Token | 浅色 | 深色 | 用途 |
|---|---|---|---|
| `--uiBgCanvas` | `#F7F7F8` | `#0D0D0F` | 应用底色、画布底色 |
| `--uiBgSurface` | `#FFFFFF` | `#161618` | 停靠面板、侧栏 |
| `--uiBgNode` | `#FFFFFF` | `#1E1E21` | 节点卡片、卡片。浅色对 canvas 1.071，靠阴影分层；深色对 canvas 1.168，直接用更亮的面 |
| `--uiBgElevated` | `#FFFFFF` | `#1E1E21` | 菜单、下拉、弹出层、对话框 |
| `--uiFillSubtle` | `rgba(24,24,27,0.035)` → 白底 `#F7F7F7` | `rgba(255,255,255,0.05)` → elevated 上 `#29292C` | ghost 悬停、选中的菜单项、列表选中 |
| `--uiFillDefault` | `rgba(24,24,27,0.06)` → `#F1F1F1` | `rgba(255,255,255,0.08)` → `#303033` | 次要按钮、输入框底板、菜单项悬停 |
| `--uiFillStrong` | `rgba(24,24,27,0.09)` → `#EAEAEA` | `rgba(255,255,255,0.12)` → `#39393C` | 次要按钮悬停、当前工具、输入框悬停 |

三档填充对白底分别是 1.071 / 1.129 / 1.203（浅），对 bgElevated 是 1.146 / 1.264 / 1.445（深）。`fillStrong` 上只放 textPrimary、textSecondary 和图标，不放 textTertiary。

### 2.2 中性色：文字与线

| Token | 浅色 | 对 canvas / surface / 悬停底 `#F1F1F1` | 深色 | 对 canvas / surface / elevated |
|---|---|---|---|---|
| `--uiTextPrimary` | `#18181B` | 16.55 / 17.72 / — | `#F4F4F5` | 17.66 / 16.44 / 15.13 |
| `--uiTextSecondary` | `#52525B` | 7.22 / 7.73 / 6.84 | `#B4B4BC` | 9.43 / 8.77 / 8.07 |
| `--uiTextTertiary` | `#6B6B74` | 4.93 / 5.28 / 4.67 | `#9A9AA3` | 6.96 / 6.48 / 5.96 |
| `--uiTextDisabled` | `#A1A1AA` | 2.39 / 2.56 / — | `#5C5C64` | 2.93 / 2.73 / 2.51 |
| `--uiBorderControl` | `#85858E` | 3.42 / 3.66 / — | `#6E6E77` | 3.85 / 3.58 / 3.29 |
| `--uiBorderDefault` | `#E0E0E4` | 1.23 / 1.32 / — | `#2E2E33` | 1.44 / 1.34 / 1.23 |
| `--uiBorderSubtle` | `#ECECEF` | 装饰 | `#222225` | 装饰 |

文字目标 ≥ 4.5，表达状态的图形目标 ≥ 3。深色 textTertiary 在菜单悬停底上为 4.71。`borderStrong` 已废弃：输入框不描边，悬停也不换边框。

### 2.3 品牌色 `#FF3D24`（D1）

白字压在 `#FF3D24` 上只有 3.53，只够大字（≥ 24px 常规或 ≥ 18.66px 加粗），所以它不能做白字主按钮。

| Token | 浅色 | 深色 | 用途与对比度 |
|---|---|---|---|
| `--uiBrand` | `#FF3D24` | `#FF3D24` | 只做图形和指示：Logo、未读点、开关开启轨道、复选框选中底、进度条、激活标签指示条、输入光标、正在拖出的连接线、选区框、大字展示 |
| `--uiBrandFill` | `#D02E19` | `#D02E19` | 主按钮底色，白字 5.14（D18） |
| `--uiBrandFillHover` | `#BD2815` | `#DA311B` | 主按钮悬停；浅色白字 6.04，深色变亮而非变暗（白字 4.73） |
| `--uiBrandFillPressed` | `#B32512` | `#C62B17` | 主按钮按下、键盘焦点；白字 6.58 / 5.59 |
| `--uiBrandText` | `#D02E19` | `#FF806B` | 品牌文字和链接；浅色对 surface 5.14，深色对 surface 7.36 |
| `--uiBrandTint` | `#FFF4F2` | `#3B1C17` | 品牌淡底（徽标、提示）；浅色上 `#D02E19` 字 4.77，深色上 `#FF806B` 字 6.27 |
| `--uiBrandTintStrong` | `#FEE9E5` | `#4C221B` | 按钮键盘焦点底板；浅色上 `#D02E19` 字只有 4.40，这层底上的品牌文字用 `#BD2815`（5.18） |

- 规则 1：`#FF3D24` 永远不承载小号白字，需要红底白字的地方用 `--uiBrandFill`。
- 规则 2：品牌色是唯一的强调色，每个区域最多一个品牌色实心按钮。
- 规则 3：品牌色不做大面积背景，大面积只能用 `--uiBrandTint` / `--uiBrandTintStrong`。

### 2.4 语义色（淡底 + 深字 + 图标）

| 角色 | 浅色 淡底 / 文字 / 图标 | 深色 淡底 / 文字 / 图标 | 深色对比度（文字对淡底 / 对 surface；图标对淡底） |
|---|---|---|---|
| danger（色相 12°） | `#FFEFF0` / `#A6344C` / `#D14A65` | `#3B1D22` / `#F7A3AD` / `#EA808F` | 7.80 / 9.29；5.76 |
| danger 悬停淡底 | `#FEDFE2` | `#4D252B` | 深色文字 6.69 |
| warning（75°） | `#FEF2E1` / `#855904` / `#AB7302` | `#382811` / `#E4B572` / `#D49838` | 7.54 / 9.60；5.64 |
| success（150°） | `#E8F9EB` / `#057836` / `#059A46` | `#153320` / `#8ED09C` / `#62BB78` | 7.63 / 10.03；5.83 |
| info（250°） | `#EBF5FF` / `#0465AF` / `#0683DF` | `#152D42` / `#8CC3FC` / `#60AAF3` | 7.62 / 9.75；5.75 |

Token 名为 `--ui{Danger|Warning|Success|Info}{Tint|Text|Icon}`，另有 `--uiDangerTintHover`。

**危险色与品牌色怎么不混**：危险色相 12°（偏玫红），品牌色相 31°（偏橙红），只靠色相不够，所以再用处理方式区分：品牌色是唯一可以实心填充的颜色；危险色永远是“淡底 + 危险色文字和图标”，危险确认按钮也是淡底按钮；危险项必须带图标（D20）。

## 3. 节点色板与编号

每个新建节点拿到一个画布内递增、永不复用的编号 `serial`；颜色由编号决定：`colorIndex = ((serial − 1) × 5) mod 12`。相邻编号在色相环上相隔约 122°，任意连续 12 个编号的颜色互不相同。颜色从不单独承载信息，编号徽章才是身份标识。

### 3.1 色板（12 色，D4）

色相从 65° 到 335°，步长 24.5°，跳过品牌与危险色所在的 5°–50°。每色四层：淡底 Tint、文字 Text、中间调 Mid、选中底板 Selected。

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

- 生成参数（OKLCH，超出 sRGB 时降低彩度）：浅色淡底 L 0.945 / C 0.05，文字 L 0.45 / C 0.10，中间调 L 0.62 / C 0.11；深色淡底 L 0.31 / C 0.05，文字 L 0.86 / C 0.075，中间调 L 0.64 / C 0.10。选中底板 = 淡底 50% 叠白（浅）/ 淡底 60% 叠 `#1E1E21`（深）。
- 检查结果：徽章文字对淡底最低 6.17（浅）/ 8.55（深）；中间调对画布最低 3.21 / 5.48；选中徽章 `#18181B` 字对中间调实底最低 4.62 / 5.00；选中徽章对选中底板最低 3.21 / 4.18。相邻色相的淡底在浅色下几乎分不开（ΔE 最低 0.011），所以身份必须靠编号徽章。
- 选中徽章字色两套主题都用 `--uiOnNodeSolid` `#18181B`；白字在 12 色上全部不达 4.5（D16）。

### 3.2 节点色的呈现位置

| 位置 | 规格 |
|---|---|
| 编号徽章 | 标题栏最左侧；高 20、最小宽 20、左右内边距 6、圆角 full；字号 11/20、字重 600、`tabular-nums`；底为节点淡底，字为节点文字色；选中时换中间调实底 + `#18181B` 字（D16）。正文和 Agent 中引用写作 `#7` |
| 连接点 handle | 直径 10；未连接填节点底色 + 2px 中间调描边，已连接填中间调 |
| 连线（D6） | 默认取源节点中间调 1.5px；悬停、选中 2.5px，不加光晕；运行中 6 6 虚线流动；保留主题 / 自定义 / 隐藏模式作为设置项 |
| 正在拖出的连接线 | 1.5px 品牌色 `#FF3D24` 虚线 4 4；不可连接时变危险图标色 |
| 小地图 | 节点矩形填中间调，圆角 2；视口以外盖 bgCanvas 60% 遮罩，视口本身不画框 |
| 选中底板 | 整块卡片底板换成 `--uiNodeSelected`，同时把编号徽章换成中间调实底作为第二个提示（D7、D16） |
| 分组节点 | 不编号、不着色：bgNode 上叠 fillSubtle，无描边，圆角 md 12，标题 12px textSecondary |
| 不使用节点色 | 标题文字、正文、大面积背景（选中底板除外） |

### 3.3 编号规则

| 操作 | 编号 | 说明 |
|---|---|---|
| 新建（菜单、拖入文件、Agent 工具创建） | 取 `nextNodeSerial` 后加 1 | 拖入多个文件按落点顺序连续取号 |
| 删除 | 号码作废，不回收 | 保证对话、日志里引用的 `#7` 永远指向同一个节点或不存在 |
| 撤销删除 / 撤销新建再重做 | 恢复原编号与原颜色 | 撤销不让 `nextNodeSerial` 回退 |
| 创建副本（⌘D）、复制粘贴（同画布、跨画布、剪贴板）、剪切粘贴 | 新编号、新颜色 | 忽略来源 serial，号码永不复用；剪切等于删除加粘贴，撤销剪切恢复原编号（D5） |
| 分组节点 `canvasGroup` | 不编号 | 分组是容器，不是工作节点 |
| 打开没有编号的旧画布 | 按 `nodes` 数组顺序从 1 补号 | `nextNodeSerial` = 最大编号 + 1，下次保存写入 |
| 加载时发现重复编号 | 保留先出现的，后者重新取号 | 防止手工合并文件造成冲突 |
| 用户手动改色 | 编号不变，写入 `colorIndex` 覆盖 | 节点右键菜单「节点颜色」子菜单提供 12 色 |

### 3.4 持久化

- 节点顶层 `serial: number`、可选 `colorIndex: number`（0–11），不放进 `data`，避免与插件自己的 `data` 冲突。
- 画布级 `canvas.data.nextNodeSerial: number`。
- 颜色不落盘：按 `colorIndex ?? ((serial − 1) × 5) % 12` 计算，在节点根元素写入 `--uiNodeTint`、`--uiNodeText`、`--uiNodeMid`、`--uiNodeSelected`，供节点骨架、连线、小地图和插件读取。

## 4. 字体

| 档位 | 字号 / 行高 token | 值 | 字重 | 用途 |
|---|---|---|---|---|
| caption | `--uiFontCaption` / `--uiLineCaption` | 11 / 16 | 400，徽章 600 | 徽章、时间戳 |
| label | `--uiFontLabel` / `--uiLineLabel` | 12 / 16 | 400 / 500 | 辅助标签、表单说明、快捷键 |
| bodySm | `--uiFontBodySm` / `--uiLineBodySm` | 13 / 20 | 400 / 500 | 界面默认：菜单、按钮、输入框、节点内容（D9） |
| body | `--uiFontBody` / `--uiLineBody` | 14 / 22 | 400 | 阅读正文：对话消息、文档、对话框说明（D9） |
| titleSm | `--uiFontTitleSm` / `--uiLineTitleSm` | 14 / 20 | 600 | 节点属性等小标题 |
| title | `--uiFontTitle` / `--uiLineTitle` | 16 / 24 | 600 | 对话框标题 |
| heading | `--uiFontHeading` / `--uiLineHeading` | 20 / 28 | 600 | 页面标题 |
| display | `--uiFontDisplay` / `--uiLineDisplay` | 28 / 36 | 600 | 首页大标题 |
| mono | `--uiFontMono` | 12 / 18 | 400 | 代码 |

- 字号 token 都乘以 `--uiFontScale`（默认 1，设置中 85–125%），组件不写裸字号（D23）。字重只用 400、500、600；所有数字场景（编号、缩放比例、表格、计时）用 `tabular-nums`。
- `--uiFontSans`：`"PingFang SC", -apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", system-ui, "Hiragino Sans GB", "Microsoft YaHei UI", "Noto Sans CJK SC", sans-serif`。`:lang()` 覆盖繁中、日、韩、阿拉伯语系、泰语、天城文的 CJK / 文种段，前提是切换语言时同步 `html[lang]`。
- `--uiFontMono`：`ui-monospace, "SF Mono", "JetBrains Mono", "Cascadia Mono", Menlo, Consolas, monospace`，取代各处自写的等宽栈。
- 使用系统字体，不打包 Web 字体（D10）。

## 5. 间距

| Token | 值 | 典型用途 |
|---|---|---|
| `--uiSpace2` | 2 | 胶囊内按钮间距、分段控件内边距 |
| `--uiSpace4` | 4 | 胶囊内边距、卡片内嵌媒体的内缩 |
| `--uiSpace6` | 6 | 菜单 / 下拉容器内边距（四边）、分割线上下间距、按钮内图文间距 |
| `--uiSpace8` | 8 | 菜单图文间距、独立胶囊之间、按钮组、对话框标题到正文 |
| `--uiSpace12` | 12 | 面板内边距、节点内容区、浮层与视口边缘 |
| `--uiSpace16` | 16 | 卡片内边距、表单项之间、菜单文字与尾部的最小间距 |
| `--uiSpace20` | 20 | 对话框内边距（四边）、正文到底部按钮、画布点阵间距 |
| `--uiSpace24` | 24 | 设置页分区内边距 |
| `--uiSpace32` | 32 | 页面分区 |
| `--uiSpace40` / `48` / `64` | 40 / 48 / 64 | 首页大区块、欢迎页 |

以 4px 为网格，6 是唯一的非 4 倍数，只用于浮层容器内边距、分割线间距和按钮内图文间距。菜单行左右内边距 9 是组件级 token `--uiMenuItemPaddingX`（= 内缩 15 − 容器 6），只用于菜单族的行、分组标题和分割线左右 margin，其他组件不得引用。

## 6. 圆角

| Token | 值 | 用于 |
|---|---|---|
| `--uiRadiusSm` | 8 | 提示 tooltip、标签、缩略图、代码块、节点和卡片里的内嵌媒体 |
| `--uiRadiusMd` | 12 | 节点卡片、卡片、多行输入框、浮动面板、小地图、提示条，以及菜单 / 下拉里的行高亮 |
| `--uiRadiusLg` | 18 | 菜单、下拉、弹出层、对话框、移动端底部弹层上沿 |
| `--uiRadiusFull` | 9999px | 所有单行控件：按钮、图标按钮、单行输入框、选择器触发器、分段控件、独立胶囊、徽章、开关 |
| 例外 | 4 | 只有复选框（16×16） |

**同心规则**：内边距小于外圆角时，内圆角 = 外圆角 − 内边距；内边距不小于外圆角时，内层用自己组件的 token。

| 外层 | 外圆角 | 内边距 | 内层圆角 |
|---|---|---|---|
| 菜单 / 下拉 / 弹出层 | lg 18 | 6 | 行高亮 md 12 |
| 节点卡片 / 卡片 | md 12 | 4（内嵌媒体） | sm 8 |
| 独立胶囊、分段控件 | full | 4 / 2 | full |
| 对话框 | lg 18 | 20 | 内部元素用自己的 token |
| 多行输入框 | md 12 | 4（内嵌标签） | sm 8 |

整套只有 8 / 12 / 18 / full 加复选框 4；不提供用户调节（D3），也不用 `calc()` 在 token 上乘系数造出新值。

## 7. 阴影、材质与遮罩

| 层级 | Token | 浅色 | 深色 | 用于 |
|---|---|---|---|---|
| e0 平面 | — | 无 | 无 | 停靠面板（面板之间 1px borderDefault 分隔） |
| eNode | `--uiShadowNode` | `0 1px 2px rgba(24,24,27,.05), 0 6px 16px rgba(24,24,27,.05)` | `0 2px 6px rgba(0,0,0,.36), 0 10px 24px rgba(0,0,0,.32)` | 节点卡片、卡片（取代 1px 边框）、聚焦抬起的输入框 |
| e1 浮动 | `--uiShadowFloat` | `0 2px 6px rgba(24,24,27,.06), 0 8px 20px rgba(24,24,27,.06)` | `0 4px 12px rgba(0,0,0,.42), 0 12px 28px rgba(0,0,0,.38)` | 画布独立胶囊、小地图、浮动 Agent、选区工具条、提示消息 |
| e2 菜单 | `--uiShadowMenu` | `0 4px 12px rgba(24,24,27,.08), 0 16px 36px rgba(24,24,27,.10)` | `0 8px 20px rgba(0,0,0,.50), 0 24px 48px rgba(0,0,0,.48)` | 菜单、下拉、弹出层 |
| e3 对话框 | `--uiShadowDialog` | `0 12px 32px rgba(24,24,27,.14), 0 32px 64px rgba(24,24,27,.14)` | `0 16px 40px rgba(0,0,0,.58), 0 40px 80px rgba(0,0,0,.56)` | 对话框、抽屉 |
| 卡面淡色 | `--uiCardTintMix` | `16%` | `7%` | Coda 卡牌卡面：`color-mix(in srgb, <头像色> var(--uiCardTintMix), var(--uiBgElevated))`，只铺淡淡一层 |

| 材质 | 浅色 | 深色 | 规则 |
|---|---|---|---|
| `--uiMaterialGlass` | `rgba(255,255,255,0.84)` + `backdrop-filter: blur(20px) saturate(180%)` | `rgba(30,30,33,0.82)` + 同上 | 只用于 e1 层，每屏同时不超过 4 块；不支持 `backdrop-filter`、`prefers-reduced-transparency: reduce`、低端移动设备时回退为 bgElevated 实色 |
| `--uiScrim` | `rgba(15,15,18,0.36)` | `rgba(0,0,0,0.56)` | 对话框背后，不加模糊 |

所有浮层不加 1px 描边。深色下菜单与节点同为 `#1E1E21`，菜单叠在节点上时只靠 e2 阴影分开（D19）。

## 8. 层级 z-index

| Token | 值 | 内容 |
|---|---|---|
| 组件内部 | 0 / 1 / 2 | 组件根元素加 `isolation: isolate`，内部只用这三个值 |
| `--uiZCanvasOverlay` | 10 | 选区框、对齐线、选区工具条 |
| `--uiZCanvasControls` | 20 | 画布独立胶囊、小地图 |
| `--uiZFloatingPanel` | 30 | 浮动 Agent、任务日志面板 |
| `--uiZSticky` | 40 | 吸顶的头部 |
| `--uiZDrag` | 50 | 拖拽预览 |
| Element Plus 托管 | 2000 起递增 | 菜单、弹出层、提示、对话框；`ElConfigProvider` `zIndex=2000` |
| `--uiZPopover` | 2050 | 自绘、需压过 Element Plus 对话框的弹出层（D24） |
| `--uiZNotification` | 2100 | 自绘的通知与顶层提示（D24） |

组件代码里不手写 100 以上的值，需要时用上面的 token。

## 9. 动效

### 9.1 常规 token

| Token | 值 | 用于 |
|---|---|---|
| `--uiDurationInstant` | 80ms | 按下、开关切换 |
| `--uiDurationFast` | 140ms | 悬停、底板颜色变化、退出 |
| `--uiDurationBase` | 200ms | 菜单、弹出层进入；输入框聚焦抬起 |
| `--uiDurationSlow` | 280ms | 对话框、面板、底部弹层；消息的次要元素淡入 |
| `--uiEaseStandard` | `cubic-bezier(0.2, 0, 0, 1)` | 通用状态变化 |
| `--uiEaseEnter` | `cubic-bezier(0, 0, 0, 1)` | 进入：从触发点展开 |
| `--uiEaseExit` | `cubic-bezier(0.3, 0, 1, 1)` | 退出：时长约为进入的 0.7 倍 |

### 9.2 基本规则

- 菜单和弹出层：opacity 0→1，scale 0.97→1，`transform-origin` 指向触发器；退出只淡出，用 Fast。
- 只动 `transform` 和 `opacity`；底板颜色过渡用 `background-color` 140ms。例外：设置中心切换分类或内容增减时，内容外层高度用 Slow + OutExpo 从旧值伸缩到新值；小节折叠用 `grid-template-rows` 0fr ↔ 1fr 同一时长曲线，期间外层直接跟随，不叠两层动画。节点卡片不做阴影、尺寸或 filter 动画，选中底板直接切换。

### 9.3 弹簧与编排动效（D22）

| Token | 值 | 用于 |
|---|---|---|
| `--uiDurationSpring` | 560ms | 弹簧动效的总时长 |
| `--uiEaseSpring` | `cubic-bezier(0.34, 1.56, 0.64, 1)`，峰值约 1.098（D28） | 带初速度、回弹约 10% 的出现、飞入与 Coda 实体（卡牌、悬浮按钮）的位移 |
| `--uiEaseOutExpo` | `cubic-bezier(0.16, 1, 0.3, 1)` | 不回弹的整体顶起、展开、淡入 |

- **弹簧只用于“新内容到达”和 Coda 实体**：对话消息与消息分段的出现、工具调用行图标弹出、“回到底部”按钮飞入、进度条切换；Coda 卡牌、悬浮按钮、模式选择页的位移。菜单、对话框、普通控件的悬停与选中不用弹簧。弹簧只有 `--uiEaseSpring` 一条，组件和 JS 不另写回弹曲线。
- **回弹只作用于 `transform`**，opacity 同时用 `--uiEaseOutExpo` 走 Base 或 Slow，避免透明度过冲。
- **编排**：同一批元素错峰出现，每项间隔 36–45ms，最多错峰 12 项；主体先到，次要元素（时间、操作按钮）在主体后 160ms 内淡入。
- **错误提示**可用一次短促横向抖动（约 420ms，`--uiEaseOutExpo`），不循环。
- 长列表滚动跟随、媒体出现等整体位移用 `--uiEaseOutExpo`，不用弹簧。

### 9.4 模式切换

Coda 与 Work 两种模式切换时，新层以触发按钮中心为圆心用 `clip-path: circle()` 揭开（半径到视口最远角），再让带 `data-rise` 的元素（头像、卡片）从下方 28px、scale 0.92 依次浮起。`clip-path` 由合成器处理，是 §1 原则 8 唯一允许的例外，只用于整层切换。JS 里的动画（Web Animations API）不得另写曲线和时长，统一读取 §9.1 / §9.3 的 token 值；时长或曲线需要新档位时先加 token。

### 9.5 减弱动效

`prefers-reduced-motion: reduce` 时所有 `--uiDuration*` 置 0：取消位移、缩放、弹簧和圆形揭开，连线流动和进度条改为静态。JS 动画开始前统一经 `reducedMotion()` 判断，命中时直接跳到终态。

## 10. 图标

| 尺寸 | 描边 | 用于 |
|---|---|---|
| 14 | 1.75 | 菜单尾部 chevron / 对勾、与 12px 文字同行 |
| 16 | 1.75 | 默认：按钮 32、菜单行、节点标题栏 |
| 18 | 1.75 | 画布胶囊里的图标按钮、按钮 40 |
| 20 | 1.75 | 移动端工具条、空状态小图标 |
| 40 / 48 | 1.25 | 空状态插图 |

统一使用 Tabler（`@tabler/icons-vue`），颜色为 `currentColor`：菜单里默认 textSecondary，危险项用 dangerIcon，按钮里跟随按钮文字。图标按钮必须有 `aria-label`。RTL 下镜像方向箭头、chevron、撤销 / 重做、返回、侧栏展开；播放、媒体、品牌类图标不镜像。

## 11. 组件规范

### 11.1 按钮与图标按钮

| 属性 | 小 28 | 中 32（默认） | 大 40 |
|---|---|---|---|
| 高度 / 圆角 | 28 / full | 32 / full | 40 / full |
| 左右内边距 | 10 | 14 | 18 |
| 字号 / 字重 | 12 / 500 | 13 / 500 | 14 / 500 |
| 图标 / 间距 | 14 / 6 | 16 / 6 | 18 / 8 |
| 图标按钮 | 28×28，图标 16 | 32×32，图标 16 | 40×40，图标 18 |

| 变体 | 默认 | 悬停 | 按下 |
|---|---|---|---|
| primary（每个区域最多一个） | brandFill + `#FFFFFF` 字 | brandFillHover | brandFillPressed |
| secondary | fillDefault 底、textPrimary 字 | fillStrong | fillStrong + scale 0.97 |
| ghost | 透明 | fillSubtle | fillDefault |
| danger | dangerTint 底、dangerText 字、dangerIcon 图标 | dangerTintHover | dangerTintHover |
| link | brandText 文字 | 加下划线 | — |

所有按钮都是胶囊，纯图标按钮是圆形。没有任何变体使用 `border` 或 `outline`。移动端通过 `::before` 把点击区域扩到 44×44。禁用态 `opacity: 0.4; cursor: not-allowed`，无悬停变色。

### 11.2 独立式工具条

- 一组功能就是一块独立胶囊：高 40，内边距 4（四边），圆角 full，材质 glass，阴影 e1，无描边。胶囊之间间距 8，胶囊内不用竖线分隔；需要分隔就拆成新的一块，每块最多 5 个按钮。
- 胶囊内是 32 的 ghost 图标按钮，图标 18；当前工具用 fillStrong 底板。最重要的单一操作可以是单独一颗 40 的 brandFill 圆形按钮。
- 画布布局：左上工作区菜单；底部居中工具；左下缩放（− 100% +，数字最小宽 48）；右下小地图。选区工具条悬浮在选区包围盒上方 12px，碰到视口边缘时翻到下方。

### 11.3 浮动菜单、下拉与对话框（参照 P2）

| 组件 | 规格 |
|---|---|
| 菜单 / 下拉容器 | bgElevated 实色，无描边，圆角 lg 18，内边距 6（四边），阴影 e2；宽最小 180、最大 320，常用 200–240；与触发器间距 6；距视口边缘 ≥ 12 |
| 菜单行 | 高 34，左右内边距 `--uiMenuItemPaddingX` 9，高亮圆角 md 12（18 − 6 同心），内容距容器四边都是 15；结构 `[图标 16][8][文字 13/20 单行省略][≥ 16][尾部]`；图标 textSecondary |
| 尾部 | 快捷键 12/16 textTertiary（行悬停时改 textSecondary）；子菜单 chevron 14 textTertiary；单选对勾 14 textPrimary；末端距容器 15，RTL 下 chevron 镜像 |
| 行状态 | 悬停和键盘高亮：fillDefault；当前选中项：fillSubtle + 尾部对勾；危险项悬停：dangerTint；禁用：textDisabled，无悬停 |
| 分割线 | 1px borderSubtle，上下 margin 6，左右 margin 9（距容器边 15，与图标盒对齐） |
| 分组标题 | 高 28，左右内边距 9，11/16 textTertiary，只在需要时使用 |
| 子菜单 | 与父菜单水平重叠 −6，悬停 120ms 后展开 |
| 共用菜单行规格 | 右键菜单、工作区菜单、子菜单、下拉选择器选项、自动补全候选、命令面板结果行 |
| 对话框内的列表 | 行规格同菜单（34 / 9 / 12），放在对话框 20 的内边距里，不另加容器内边距 |
| 下拉选择器面板 | 同菜单；最大高 320，超出滚动，滚动时容器内边距不变 |
| 键盘 | 方向键移动，Enter 执行，Esc 逐级关闭，首字母跳转；键盘高亮与悬停同一样式 |
| 对话框（竖向卡片，D26） | 宽 300，bgElevated，无描边，圆角 lg 18，内边距 20（四边），阴影 e3，遮罩 scrim；高度随内容，最高 85vh，超出时正文滚动、图标标题与按钮固定 |
| 对话框头部 | 顶部居中 48 圆形图标徽章（图标 24）：危险确认 dangerTint + dangerIcon，成功 / 信息提示用对应 Tint + Icon，创建类 brandTint + brandFill，输入与其他 fillDefault + textSecondary；徽章到标题 12；标题 16/24 600 居中；关闭按钮为 28 ghost 图标按钮，固定在右上角（确认框可省略，用取消或 Esc 关闭） |
| 对话框正文与底部 | 标题到正文 12；只有一段说明时正文 14/22 textSecondary 居中，表单、列表与多段内容左对齐；正文到按钮 20；按钮竖排铺满宽度，高 40、字号 14，间距 8，主操作在上；危险确认用淡底 danger 按钮放在主操作位置 |
| 工作窗（竖向卡片，D30） | 设置中心、素材库、插件 / 技能 / Agent 编辑器、附件与媒体预览、全文搜索、快速打开、分析报告等以操作内容为主的窗口，与对话框同一套卡片语言：宽 420 / 520 / 600 三档，高度随内容、最高 85vh，只有中间内容区滚动；头部同对话框（媒体预览可用媒体本身代替图标徽章，徽章下可加 12/16 textTertiary 副标题）；有提交动作时按钮同对话框竖排，即时生效或回车执行的窗口不放底部按钮；原左侧导航改为标题下方的分段控件 |
| 宽幅例外 | 只有画布 / 视口类窗口保持宽幅或全屏（加 `wideDialog` 或用 `fullscreen`）：浏览器面板、3D 场景编辑器、全景查看器、全屏媒体预览、文本节点的全屏编辑；标题左对齐，按钮 32 横排末端对齐 |
| 焦点 | 打开时焦点进入第一个可操作元素并锁定在对话框内，Esc 关闭，关闭后回到触发器 |
| 移动端（≤ 640px，D27） | 菜单行高 44（左右内边距仍为 9）；对话框与工作窗改为底部弹层：全宽，上沿圆角 lg 18，顶部居中 4×36 拖拽条，适配 `env(safe-area-inset-bottom)`（D13）；卡片对话框在弹层里保持纵向排版 |

参考图 P2 实测（2 倍图换算为 CSS px）：容器约 200 × 279，深色底 `#1D1D1D`、约 19–20 圆角、约 1px `#333333` 发丝边；规范取 bgElevated、lg 18、去掉发丝边、四边内边距 6；行中心距 34（D17），跨分割线 47（参考图 44.5），首行中心距顶 23（参考图 22）。

### 11.4 输入、面板、标签页

| 组件 | 规格 |
|---|---|
| 单行输入框 / 选择器触发器 | 高 28 / 32 / 40，圆角 full，左右内边距 12，无描边。默认 fillDefault；悬停 fillStrong；聚焦抬起为 bgElevated + eNode（`--uiShadowNode`），光标 `caret-color` 用品牌色；错误时 dangerTint 底板，下方 12/16 dangerText 说明并带图标（D8） |
| 多行输入框 | 圆角 md 12，内边距 8 12，最小高 64，状态同上 |
| 开关 | 开启：轨道 brand `#FF3D24`，白色滑块；关闭：fillStrong 轨道 + 1.5px borderControl 内描边和滑块（控件本身的形状，不是外框） |
| 复选框 / 单选 | 16×16，复选框圆角 4；未选中 1.5px borderControl；选中 brand 实心 + 白色对勾 |
| 滑块 | 轨道 4 高 fillStrong，已填充 brand，滑块 16 圆形白底 + e1 |
| 停靠面板 | bgSurface，面板之间 1px borderDefault，无阴影；面板头高 40，标题 13/20 600，内边距 12 / 16 |
| 浮动面板 | bgElevated 实色，圆角 md 12，阴影 e1，无描边，距视口 12 |
| 分段控件（≤ 5 项） | 高 32，fillDefault 底，内边距 2，选中项 28 高胶囊：浅色 bgElevated + e1，深色 fillStrong |
| 分类栏（工作窗顶部，≤ 6 项） | 一行等宽、不横向滚动；fillSubtle 底（吸顶时叠在 bgElevated 上），内边距 4，圆角 md 12；每项高 48，图标 18 在上、名称 label 12/16 在下，圆角 sm 8；选中只换 fillStrong 底板 + textPrimary，不加阴影（D31）。设置中心分为 通用 / 账号 / 扩展 / 连接 / 个性化 / 关于，同一分类内的多项用小标题与分隔线依次排开；工作窗内不显示滚动条 |
| 下划线标签页 | 高 36，文字 13 / 500，未选中 textSecondary；激活 textPrimary + 2px brand 指示条（圆角 full，宽等于文字） |
| 停靠面板标签 | 高 32，激活 bgSurface + textPrimary，未激活 textSecondary；关闭图标 14 只在悬停和激活时显示 |

输入框始终带可见标签或占位符（补救 §14 的 1.4.11 风险）。

### 11.5 画布节点卡片与连线

| 部位 | 规格 |
|---|---|
| 卡片 | 默认宽 224，最小宽 160；bgNode，无描边，圆角 md 12，阴影 eNode |
| 标题栏 | 高 36，左右内边距 10 / 8，`[编号徽章][8][类型图标 16 textSecondary][标题 13/20 500 单行省略][操作按钮]`；操作按钮为 24 ghost 图标按钮，悬停才显示（触控设备常驻） |
| 内容区 | 内边距 4 12 12，字号 13/20；内部控件用 28 尺寸；内嵌媒体内缩 4、圆角 sm 8 |
| 状态 | 悬停：只显示标题栏操作按钮；选中：节点色选中底板 + 徽章中间调实底；运行中：标题栏底部 2px 中间调进度条；错误：类型图标换成危险图标、内容区危险文字，不加边框；禁用 / 旁路：内容区不透明度 0.5 |
| 远景降级 | 缩放 < 0.4 时隐藏内容区控件，只渲染徽章和标题 |
| 画布底 | bgCanvas 加点阵：点 1px，间距 20，浅 `#D4D4D8`、深 `#2A2A2F`，装饰 |
| 框选 | 选区矩形填品牌色 6%，1px 品牌色描边（这是选区，不是组件外框） |

### 11.6 Coda 对话界面

Coda（bot 模式）是产品本体，界面比画布更“有生气”：允许弹簧动效（§9.3）、卡牌上浮和头像表情，但颜色、圆角、阴影、字号仍只用本规范的 token。实现位于 `apps/desktop/web/src/components/bot/` 与 `components/agent/conversation/`。

**页面结构**

| 部位 | 规格 |
|---|---|
| 模式层 | 全屏 bgCanvas；对话区宽 `min(100%, 820px)` 居中，正文 body 14/22 |
| 卡牌栏（底部） | 横向滚动，左右两端用 `mask-image` 渐隐；卡牌间距 12（窄屏 8）；展开的分组为 fillSubtle 底、圆角 lg 18、内边距 8；适配 `env(safe-area-inset-bottom)` |
| 卡牌 | 76×96（≤ 760px 为 62×80），圆角 md 12；卡面 bgElevated + eNode；头像 40（窄屏 32），名称 label 12/16 textSecondary |
| 悬浮按钮（模式开关、用户菜单、版本更新） | 左下角 44 圆形，glass 材质 + e1；图标 20；距视口 16 并适配安全区；检测到有更新时在用户按钮上方显示云下载图标（`--uiBrand` 重点色）的更新按钮，点击直接弹出「下载并更新」胶囊按钮 |
| 用户菜单 | 按 §11.3 菜单规格，行最小高 40；从上到下是积分、互联、支持、反馈、设置、账号 |
| 报错通知 | 页面右上角（距视口 16，macOS 窗口在拖动带下方）的独立胶囊：glass + e1，`--uiZNotification`；`[32 Coda 头像][12][文字 body 14/22 500][12][primary 按钮「报告给开发者」][28 ghost 关闭]`，内边距 8；出现用弹簧（transform）+ OutExpo（opacity），离开只淡出；12 秒自动收起，指针停留或键盘聚焦时暂停；≤ 640px 铺满宽度、上沿 lg 18 圆角，按钮换到第二行铺满 |
| 反馈弹窗 | 工作窗宽 420（§11.3），brandTint 徽章；提交时整张卡缩到 0.5 并上移 12，卡面淡入大号发送图标与文字（Slow + OutExpo），送达后用 `--uiEaseExit` 加速滑出视口底部、遮罩同时淡掉；失败则用弹簧弹回原样并在表单下方显示错误。减弱动效时不播放，直接关闭 |

**消息**

| 部位 | 规格 |
|---|---|
| 主人消息 | 右对齐；气泡 fillDefault，圆角 md 12，内边距 8 12，最大宽 85% |
| Coda 回复正文 | 左对齐；气泡 fillSubtle，圆角 lg 18，内边距 10 14，最大宽 85% |
| 群聊成员回复 | 左侧 28 头像 + fillSubtle 气泡（md 12，8 12，最大宽 85%） |
| 时间分隔 | label 12/16 textTertiary，上 12 下 16 |
| 消息操作 | 24 ghost 图标按钮，图标 14，在主体出现后 160ms 淡入 |
| 代码块工具栏 | 在代码块顶部正常占位；共享 `messageMarkdown` 禁用工具栏的 sticky 定位，避免虚拟消息行的 transform 与外层滚动使工具栏遮住代码。复制、折叠、下载和全屏功能保留；折叠按钮随当前状态显示「展开」或「折叠」，并同步 `aria-expanded`。通过 vue-stream-markdown 1.1.0 的公开控件定制接口读取箭头状态，升级依赖时复核该约定。 |
| 思考中 | 三个 5px textSecondary 圆点依次明暗 |
| 错误块 | dangerTint 底、dangerText 字、label 12/16、圆角 sm 8、内边距 6 10 |
| 主动停止 | 保留已输出正文，显示「已停止生成」；textSecondary、label 12/16、`role="status"`，不使用错误块。重新打开会话后沿用同样状态。 |
| 工具调用行 | 居中的 full 圆角胶囊：内边距 4 10，label 12/16 textSecondary，图标 14；悬停 fillSubtle，按下 scale 0.96；运行中文字扫光；出错或中断改 dangerText；展开详情为 fillSubtle、md 12、内边距 12 的块 |
| 内嵌卡片（授权卡、模型选择卡、打开 Work 卡） | fillSubtle 底、圆角 md 12、内边距 12、内部间距 8；头部图标 16；折叠的参数用 mono 字、fillDefault 底、圆角 sm 8、最大高 200；等待时显示操作按钮（每张卡最多一个 primary），完成后换成 label 12/16 textSecondary 状态文字 |
| 媒体 | 圆角 md 12，最大高 360；加载前按已知宽高比用 fillSubtle 占位，首次解码后淡入并从 scale 0.97 放大 |

**输入区**

| 部位 | 规格 |
|---|---|
| 输入条 | fillDefault 底，圆角 lg 18，无描边无阴影，外边距 0 12 8；单行高 48，最高 50vh；语音输入时整条换 brandTint |
| 排布 | `[模型 32][输入 flex][权限模式 28][上下文 24][语音 28][发送 32]`；发送是唯一的 brandFill 圆形按钮，停止时换停止图标 |
| 进度行 | 输入条上方固定 28 高（无进度也保留高度，防止跳动），bodySm 13/20，文字扫光；文字切换上移淡出、下方弹入 |
| 盖住消息流 | 输入区（含进度行）是不透明 bgCanvas 层，叠在消息流之上；消息视口向下延伸到输入区之下，列表底部留出等高内边距。滚到底时最新消息停在输入区上方，向上滚时内容从输入区顶边滑入其下，不另加渐变遮罩 |

**状态与例外（D25）**

- 卡牌：悬停上浮 6 并展开牌背，按下 scale 0.97，当前会话上浮 14 + e1 + 底部 16×4 品牌色指示条；运行中右上角 7px 品牌色圆点呼吸。卡牌是可拿起的实体，上浮是它的悬停态。
- 悬浮按钮（模式开关、用户菜单）：悬停 fillDefault 底 + scale 1.08，按下 scale 0.94。
- 卡牌上浮与悬浮按钮放大是原则 4 仅有的两个例外，只用于 Coda 界面与 Work 首页（§11.8）。
- 多选与拖放目标：卡牌外加 2px 品牌色环（多选另有左上角 brandFill 勾标）。与画布框选同理，这是选区标记，不是组件外框。
- 头像：默认 Coda 与新建 Coda 用形象图（圆形裁切，`--uiOnNodeSolid` 双眼另画，按表情眨眼、张望，见 `docs/botMode.md`）；没有形象的旧 Coda 仍是节点色中间调色块 + 双眼、视线跟随指针。减弱动效时静止。头像形状是插画，不受圆角四档约束。

### 11.7 设置面板版式

适用于设置中心与其他工作窗里的设置类内容。共用类由 `apps/desktop/web/src/assets/main.scss` 全局提供：`.settingSubTitle`、`.settingRow`（可加 `.clickable`）、`.settingRowText`、`.settingRowTitle`、`.settingRowDesc`、`.settingRowControl`、`.settingTag`。

- **两层为止**：对话框卡片底之上只有控件自身的底板（输入框、选择器、按钮、分段控件、开关）和选中 / 悬停底板。不用 `el-card`，不在面板里再铺 fillSubtle / fillDefault 的分组块或卡中卡。确需框住一段只读内容（代码、密钥、ID）时用一层 fillSubtle、圆角 md 12。自定义供应商列表例外：每个供应商一张 fillSubtle、md 12、内边距 12 的卡片，间距 8，卡内按钮悬停用 fillDefault；卡片外只列前三个模型，多出的写“等 N 个”。
- **分组**：分类内的多项用小标题（14/20 600）+ 1px borderDefault 分隔；项内再分组用 `.settingSubTitle`（label 12/16 400 textSecondary，上方留 24，标题后接一条 1px borderDefault 细线铺到行尾；同一行有操作按钮时细线延伸到按钮前）。
- **小节折叠**：分类内有多个小节时，小节标题是整行可点的折叠按钮（高 52，悬停 fillSubtle，标题前 3×14 圆头色标：展开为 brand、折叠为 borderControl，行尾 chevron 16，折叠时转 -90°），内容底部留 20。展开的小节标题吸附在分类栏下方（不透明 bgElevated 底，下沿 1px borderSubtle），滚到小节中段也能直接折叠，只在本小节范围内吸附。超过三项（`.settingRow`）的小节默认折叠；内容读取中（面板根 `aria-busy`）先折叠，读完再按项数决定。主人点过这一节或跳转到这一节后不再自动改变。只有一个小节的分类不折叠。
- **设置行**：左侧标题 bodySm 13/20 400 + 说明 label 12/16 textTertiary，右侧控件；最小高 48，上下内边距 12，相邻行一条 1px borderSubtle。宽度不够时控件换到下一行，不挤压文字。整行可点（打开详情、展开）时加 `.clickable`，悬停 fillSubtle，行尾 chevron 14。
- **列表**：插件、供应商、模型、快捷键等一律单列行列表，不用卡片网格；次要操作（分享、卸载、配置）放进详情或行尾 ghost 图标按钮，危险操作用淡底 danger。
- **标签与计数**：类型、状态、计数用纯文字 `.settingTag`，不加底、不加描边；只有表达状态的标签可用语义 Tint 淡底胶囊（无描边）。
- **不滚动、不横向溢出**：面板根不设高度、`overflow` 或 `max-height`，列表不分页、不内嵌滚动（小节可整体折叠），只由对话框正文滚动（不显示滚动条）。任何宽度下不出现横向滚动，放不下就换行或改竖排。
- **控件**：统一默认尺寸（按钮、输入 32 高），不用 `size="small"`；每个分类最多一个 primary 按钮。搜索框输入即过滤，不另加搜索按钮。
- **不嵌套导航**：设置中心只有顶部一层分类栏，面板内不再放标签页；原二级标签改为同一分类内的小节。
- **左对齐**：小标题、设置行、列表左边缘都对齐对话框内容区左边，面板根不加左右内边距。

### 11.8 Work 首页

实现位于 `apps/desktop/web/src/pages/home/`。四角是悬浮按钮（规格同 §11.6，全局类 `.floatButton`），中间只放项目。

| 部位 | 规格 |
|---|---|
| 左下角 | 用户按钮在上、模式开关在下，与 Coda 同一组件 `userMenu`；检测到有更新时在用户按钮上方显示云下载图标（`--uiBrand` 重点色）的更新按钮，点击直接弹出「下载并更新」胶囊按钮，用户按钮与设置行不加版本更新红点；用户、互联、支持、设置、账号都在用户菜单里 |
| 右下角 | 竖排悬浮按钮，间距 8，放素材库与本地 harness 等模块，不加底板和分隔 |
| 右上角 | 展示方式切换：独立胶囊（§11.2），两颗 32 图标按钮，当前方式 fillStrong 底板；默认排列，选择按安装保存 |
| 没有项目时 | 与 Coda 新建页同一版式：正中 116（≤ 760px 为 90）的 Work 标记，下方 16 处宽 `min(440px, 86vw)` 的名称条（高 52、圆角 full、文字居中，状态同 §11.4）；条内右端 36 的 brandFill 加号选择工作区。工作区必选：加号和回车都先选工作区，选好即创建；名称留空时取文件夹名称。此时不显示展示方式切换 |
| 背景 | 始终是字符潮汐，首次进入也一样，不加品牌色光晕 |
| 项目卡片 | bgElevated、圆角 md 12、eNode；封面内缩 4、圆角 sm 8，无图时 fillSubtle 底 + 40 文件夹图标；名称 titleSm 14/20，时间 label 12/16 textTertiary，`tabular-nums`；悬停上浮 6（弹簧），按下 scale 0.97；右上角 28 玻璃圆形操作按钮只在悬停或焦点时显示，触控设备常驻 |
| 幻灯片 | 卡片宽 `clamp(220px, 24vw, 300px)`，在页面正中排成一行；正中一张完整，其余 scale 0.9、不透明度 0.75，距离连续变化。鼠标在这一行左右移动即滑动（两端各留 12% 对应首尾），每帧向目标靠近 20%，与 Coda 卡牌栏相同；左右两端 `mask-image` 渐隐。点哪张开哪张；滚轮、触控板连续滑动，方向键逐张切换；触屏横滑后停到最近一张，点非正中的卡片先滑到正中。新建按钮固定在行的最右侧，不随滑动 |
| 排列 | 竖卡片瀑布流：内容宽 `min(100%, 1200px)`，左右各让开 76（≤ 640px 为 12）；列数按最小卡宽 180、间距 16 自适应，最多 6 列；每张放进当前最矮的一列，封面高宽比按目录名固定取 1.1 / 1.3 / 1.5，图片加载不改变版面。滚动区上下用 `mask-image` 渐隐（48），不显示滚动条。新建按钮固定在底部居中，与左右悬浮按钮同一行 |
| 进入动效 | 排列的卡片错峰 40ms 淡入并上移 12（`--uiEaseOutExpo`，最多错峰 12 项），两种展示之间只交叉淡入淡出；都不用弹簧 |

### 11.9 官网

实现位于 `apps/site/`，部署在 `codabot.app`。官网是展示页面，只比应用多三个展示 token，其余颜色、圆角、阴影、控件和动效都用本规范（D36）。

| 部位 | 规格 |
|---|---|
| 展示字号 | `--uiFontHero` `clamp(56px, 8.4vw, 148px)`、`--uiFontSection` `clamp(40px, 5.6vw, 88px)`，字重 600，只用于首屏与分区大标题；导语用 heading 20/28（≤ 640px 为 title 16/24）的 400 字重，正文仍是 14/22 |
| 分区间距 | `--uiSpaceSection` `clamp(72px, 11vw, 168px)`，内容宽 `min(100% - 两侧留白, 1200px)` |
| 品牌色 | 大标题只有句号用 `#FF3D24`（§2.3 的大字展示）；实心按钮只用于下载与运行：导航与首屏的「下载」、下载区访客当前设备那一行的按钮、画布的运行按钮（D37） |
| 导航 | 顶部左右两组独立胶囊（§11.2）加一颗 40 的 brandFill 按钮；≤ 720px 收起页面链接 |
| 首屏 | 左栏两行大标题（第二行 textSecondary，字号不超过 13vw）、导语、三颗高 48 的按钮（下载 brandFill、「Web 轻量版」secondary、「看看它能做什么」ghost；≤ 480px 各占一行）、最新版本一行；右栏是品牌线稿 `logoMark.svg` 的字符画：字符潮汐按线稿位置采样，线条用潮汐同一套字符随潮汐变换、用 textPrimary 并按线条浓淡调亮度，剖影内不画潮汐；鼠标停在附近（半径 120）时那一片逐格换回按浓淡从 `.:-=+*#%@` 取的固定字符，离开后淡回；涟漪经过时短暂打乱并泛蓝光；减弱动效时全部是固定字符。原图保留占位与读屏说明，没有 WebGL2 时照常显示。潮汐在文字区留出安静区；≤ 900px 或触屏设备（`(hover: none) and (pointer: coarse)`）不展示形象，文字在首屏垂直居中。进入时文字错峰 60ms 浮现，全页只有这一处自动动效 |
| 演示 | 对话、卡牌、授权卡、节点、连线和胶囊按 §11.2、§11.5、§11.6 的尺寸与状态复刻；看起来可点的元素都能用，不可操作的（输入条、画布工具）不做悬停反馈并对读屏隐藏 |
| 分区标题 | 左对齐，只有 Coda 与 Work 两个模式分区在标题上方写模式标记 + 名称，其他分区不加眉标；标题 `text-wrap: balance` |
| 下载 | 每个平台一行（图标、名称与要求、版本·大小·日期、按钮），行间 borderDefault 分隔；访客当前设备排第一、标「你的设备」、按钮用 brandFill。首次打开的说明用 `<details>` 默认收起；命令行放在 fillDefault 底板里并带复制按钮 |
| 交流群 | 二维码卡片固定白底（深色主题也一样，保证能扫）、lg 18 圆角、eFloat，顶部嵌 56 的 Coda 头像；群号 display 28 字号并带复制按钮 |
| 主题 | 跟随 `prefers-color-scheme`，不提供切换按钮 |

## 12. 交互状态（无外框）

所有状态都只改底板（颜色或抬起），不画 outline，不加 border，不用 box-shadow 模拟描边环，不改变尺寸。全局写 `:focus-visible` 的样式，`:focus:not(:focus-visible)` 不显示任何东西；禁止 `outline: none` 而不给底板替代。

| 状态 | 按钮 | 菜单行 | 输入框 |
|---|---|---|---|
| 悬停 | 底板加深一级（§11.1） | fillDefault | fillStrong |
| 按下 | 底板再深一级 + scale 0.97（80ms） | fillStrong | — |
| 键盘焦点 | secondary / ghost：brandTintStrong；primary：按下色；danger：dangerTintHover | fillDefault | 同聚焦 |
| 聚焦（输入） | — | — | bgElevated + eNode |
| 选中 | 当前工具：fillStrong | fillSubtle + 对勾 | — |
| 禁用 | `opacity: 0.4`，`cursor: not-allowed`，无悬停 | textDisabled，无悬停 | 同按钮 |
| 加载 | 图标位换 14 的转圈，宽度锁定，`aria-busy="true"` 并禁用重复提交；超过 300ms 才显示 | 尾部转圈 | — |
| 错误 | — | — | dangerTint + 下方说明 |

浅色 brandTintStrong 对白 1.17、深色对 elevated 1.23；输入框底板对白 1.13；节点选中底板对未选中 1.07–1.15。都低于 WCAG 1.4.11 的 3:1，已定：键盘焦点只用底板（D15）；节点选中另加徽章实底（D16）。

## 13. 密度与移动端

- 只提供一种密度：控件 32、控件字号 13、阅读 14；`--uiFontScale`（85–125%）负责整体缩放。
- 移动端（≤ 640px，三端统一）：控件高 40、点击区域 ≥ 44、画布胶囊高 48；菜单行高 44（容器内边距仍为 6）；对话框改为底部弹层。
- 触控设备（`pointer: coarse`）上标题栏操作按钮常驻显示，不依赖悬停。

### 13.1 共用前端的竖屏布局

- 桌面是业务主线，安卓、本地浏览器、设备互联和 Web 接力共用聊天组件、Store、模型和文件接口。`lib/host.ts` 描述宿主能力；窄屏布局由 CSS 断点和 `lib/viewport.ts` 决定。Android 首版仅 Coda，独立的移动导航见 §13.2；本节的 Work 窄屏适配供桌面与 Web 接力使用。
- ≤ 640px 沿用 D13 / D27：控件 40、点击区域至少 44、画布胶囊 48、底部弹层上沿 18 圆角、顶部 4×36 拖拽条。确认框与工作窗都受可见视口高度约束，正文滚动，底部避开系统安全区。
- Coda 输入区在窄屏重排为上方正文、下方模型与操作；触屏提供附件选择入口，Enter 换行，发送按钮或 Ctrl / Command + Enter 发送。触屏不自动聚焦输入框；打开输入法时消息列表自动置底，并在软键盘展开与收起期间保持贴底。键盘收起后恢复卡牌栏，会话不卸载。
- 模型列表每行提供可点击的参数与价格入口；窄屏与触屏不依赖悬停。参数详情共用 `modelDetails.vue`，窄屏通过标准底部弹层展示，选择、思考强度、上下文与输出上限继续走原有模型逻辑。
- 文件与编辑器在窄屏使用同一 Dockview 实例的最大化组切换；横屏或扩宽恢复并排布局，保留未保存正文与文件树状态。文件树维持虚拟滚动，触屏行高 44，菜单入口常驻。Agent 在窄屏为有焦点锁定的底部工作窗，不挤压画布；切换宽度不重建会话。
- 可见视口尺寸由单一监听器按帧合并更新 CSS 变量，不按尺寸重建页面或逐帧更新业务 Store。字符潮汐在触屏的非交互背景动效限制为 30fps、最高 1.5 DPR，交互涟漪保留即时响应，后台页面停止绘制；桌面原有表现保留。

### 13.2 Android 首版 Coda（2026-11-06）

按用户提供的移动端参考图重构展示层，不照搬桌面卡牌。仅提供 Coda，不提供 Work 或远程桌面界面。品牌、字号、圆角和层级仍沿用本规范；参考图里的紫色替换为 Coda 品牌色，头像使用已有 Coda 资产，不复制示例账号、聊天内容和未实现功能。

| 页面 | 结构与交互 |
|---|---|
| 会话列表 | 上方左侧设置、右侧创作与新建，均为 44 圆形按钮；分组标题可折叠；会话行最小高 88，48 头像、名称、单行最近消息、时间；底部为连接电脑按钮与 48 高搜索胶囊 |
| 聊天 | 上方返回按钮、头像与名称胶囊、详情按钮；消息列表继续虚拟滚动；底部固定一条输入区，左侧「+」打开附件、模型和上下文，右侧语音、发送，点击区域 44；不出现 Work 切换按钮或卡牌栏 |
| 消息 | 正文 title 16、行高 1.65；助手灰阶底板，最大宽 94%，用户右对齐，最大宽 88%；圆角 lg 18、内边距 12/16。用户气泡用 brandFill + `--uiTextOnBrand`（固定白色），对比度沿用 5.14 |
| 详情 | 返回与操作菜单、居中 88 头像、名称及编辑；资料库、电脑、权限为实际功能列表。不添加首版未实现的通知、定时任务或共享按钮 |
| 创作 | 返回按钮与标题；任务按提交顺序排列，描述用用户气泡，结果用助手底板或直接显示图片、视频、音频，可保存到手机；底部一行图片 / 视频 / 音乐类型胶囊与模型选择，下方输入条与 44 发送按钮。新任务按 §9.3 弹簧到达 |
| 设置 | 全屏分组列表，组容器 bgElevated、18 圆角，组间 24；组内使用 borderSubtle 分隔线。复用账号、供应商、个性化和关于面板；仅提供已有的外观和权限配置 |

移动导航通过路由记录返回层级，返回列表或设置时聊天实例保持挂载。新页面从右侧盖上时，下层页面同步左移 24%（Slow + OutExpo），返回时随上层退出（Fast + Exit）回位，只动 transform；界面控件长按不选中文字、不弹系统菜单，滚动区不显示滚动条且不把越界滚动传给外层。默认浅色（已有主题选择优先），系统栏常驻、视口固定 100%，键盘和安全区由原生容器与共用可见视口处理。桌面专属组件、工具渲染器与问题表单按需加载，手机不挂载 Work、字符潮汐或本地工具执行界面。

## 14. 无障碍与 RTL

- 对比度：文字 ≥ 4.5；大字 ≥ 3（≥ 24px 常规或 ≥ 18.66px 加粗）；表达状态的图形和控件边界 ≥ 3（WCAG 1.4.11）。
- 焦点用底板变化表达，满足 2.4.7（AA）；不满足 2.4.13（AAA），已接受（D15）。
- 已知 1.4.11 风险：无描边输入框、选中底板、按钮焦点底板。补救：输入框始终带可见标签或占位符；节点选中时徽章换中间调实底。
- 颜色从不单独表达信息：节点用编号；状态用图标加文字；危险项必有图标；连线有效 / 无效用实线 / 虚线区分。
- 仅含图标的按钮必须提供 `aria-label`；动态错误提示区使用 `role="alert"` 或 `aria-live="polite"`；流式输出的对话消息区不逐字播报。
- RTL（ar、fa、ur）：一律用逻辑属性；对话框按钮、菜单尾部、工具条顺序随 `dir` 翻转；画布、代码、URL / 邮箱 / 密码 / 数字输入框保持 LTR；节点编号始终用西文数字。
- 遵守 `prefers-reduced-motion`（§9.5）和 `prefers-reduced-transparency`（§7）。

## 15. Token 命名与框架映射

### 15.1 命名

- 格式 `--ui` + 类别 + 角色 + 状态，lowerCamelCase：`--uiTextPrimary`、`--uiBgNode`、`--uiBrandFill`、`--uiDangerTint`、`--uiRadiusLg`、`--uiShadowNode`、`--uiNodeMid`。
- 原始色板只存在于 token 文件；组件只引用语义 token。
- 主题切换：`:root` 写浅色值，`html.dark` 覆盖为深色值；SSO 与工作台另支持 `:root[data-theme="dark"]` 与 `prefers-color-scheme: dark`。
- 节点色：`--uiNode{0..11}{Tint|Text|Mid|Selected}` 两套主题各一份；节点根元素设置 `--uiNodeTint` 等四个变量。
- 废弃：v0.1 的 `accent*`、`inkFill`、`borderStrong`、`--ui-radius*`，以及 TDesign 的 `--td-*` 映射。

### 15.2 Element Plus 映射（`apps/desktop/web` 与 `packages`）

| `--el-*` | `--ui*` |
|---|---|
| `--el-bg-color` / `-page` / `-overlay` | bgSurface / bgCanvas / bgElevated |
| `--el-text-color-primary` / `-regular` / `-secondary` / `-placeholder` / `-disabled` | textPrimary / textPrimary / textSecondary / textTertiary / textDisabled |
| `--el-border-color` / `-light` / `-lighter` / `-extra-light` / `-dark` / `-darker` | borderDefault / borderSubtle ×3 / borderControl ×2；输入框、选择器、按钮、弹出层的边框全部覆盖为无 |
| `--el-fill-color` / `-light` / `-lighter` / `-extra-light` / `-dark` / `-darker` / `-blank` | fillDefault / fillSubtle ×3 / fillStrong ×2 / bgSurface |
| `--el-color-primary` | brandText（链接和选中文字）；primary 按钮单独覆盖为 brandFill；开关、复选框、滑块、进度单独覆盖为 brand |
| `--el-color-primary-light-8` / `-light-9` / `-dark-2` | brandTintStrong / brandTint / brandFillPressed；其余档位从 brand 混向 bgSurface |
| `--el-color-danger` | dangerText；danger 按钮覆盖为淡底 |
| `--el-color-success` / `-warning` / `-info` | 对应 Icon 色；消息和提示条用对应 Tint 底 + Text 字 + Icon 图标 |
| `--el-border-radius-small` / `-base` / `-round` | radiusSm / radiusSm / radiusFull；按钮、输入框、选择器覆盖为 full，弹出层、下拉、对话框覆盖为 lg 18，卡片 md 12，标签 sm 8 |
| `--el-box-shadow` / `-light` / `-lighter` / `-dark` | shadowMenu / shadowFloat / shadowNode / shadowDialog |
| `--el-font-family` / `--el-font-size-*` | `--uiFontSans` / 字号 token |
| `--el-mask-color` | materialGlass（加载遮罩）；`.el-overlay` 背景为 scrim |

**必须覆盖的外框**：`el-input`、`el-select`、`el-textarea` 用 `box-shadow: 0 0 0 1px` 画边框、聚焦时换主色环；`el-popper`、`el-dropdown`、`el-select-dropdown` 有 1px border；`el-button` 默认有 1px border。这些都在全局覆盖里设为 none，再按 §11、§12 改为底板状态。

### 15.3 TDesign

已移除（D11），不再引入；原 ConfigProvider、QRCode、chat-item、chat-reasoning 已由自有组件替代。

### 15.4 轻量前端（`apps/sso/web`）

- 只用 Vue 3 与原生语义 HTML 元素，不安装、不引入 Element Plus、TDesign 或任何第三方 UI 组件库。
- 复制桌面端 token 文件中的语义 token：背景、填充、文字、边框、品牌、语义状态、圆角、阴影、遮罩、动效、字号阶梯、间距与 `--uiMenuItemPaddingX`。新增或修改这些 token 时两处同步（D14），官网用到的子集（`apps/site/src/styles/tokens.css`）一并同步。
- 组件样式禁止裸色值、裸圆角、裸阴影（仅主按钮 brandFill 上的 `#FFFFFF` 与 `--uiOnNodeSolid` `#18181B` 例外）。
- 控件、对话框、移动端弹层与无障碍按 §11.1、§11.3、§11.4、§12、§14 实现；具体约束清单见 `docs/cloudSso.md` §11.1。
- 面向用户的登录、注册、授权、退出与账号选择页（`authStage.vue`）沿用官网（§11.9）：顶部左右独立胶囊（品牌 + 「官网」「线上 Web」），背后铺官网首屏同款字符潮汐（`glyphTide.js` 从 `apps/site/src/vendor` 复制，参数与官网一致，卡片区域为安静区；没有 WebGL2 或减弱动效时由组件自行降级），居中卡片为 lg 18 圆角 + eFloat，标题 display 28 且只有句号用 `#FF3D24`，主操作按钮铺满卡片宽度、次要操作为其下方居中的 ghost。账户中心顶部同样是品牌胶囊与胶囊按钮，问候标题用展示字号并带品牌句号。钱包的金额与支付方式卡片选中时抬起为 `--uiBgElevated` + eNode 并在右上角显示 brandFill 实底对勾（§12：不画描边环）；微信付款码卡片固定白底，深色主题下也能扫（同 §11.9 交流群二维码）。
- 管理后台左侧导航宽 176px，视口 1101–1280px 时宽 168px；≤1100px 沿用顶部导航布局。「模型调用计量」行内用户只显示用户名，不显示头像或编号；名称过长时省略，悬停显示完整名称，详细用户信息在日志详情中查看。

## 16. 决策记录

| # | 决策 | 结论 |
|---|---|---|
| D1 | 品牌色 | `#FF3D24` 体系，取代墨色方案与 `#409EFF` |
| D2 | 用户自定义主色 | 取消，删除主题色色块和取色器 |
| D3 | 圆角滑杆 | 删除，圆角只用 8 / 12 / 18 / full（复选框 4） |
| D4 | 节点色数量 | 12 色 |
| D5 | 复制、剪切粘贴的编号 | 一律取新编号；号码永不复用，撤销删除恢复原编号 |
| D6 | 连线颜色 | 跟随源节点中间调 |
| D7 | 节点选中 | 节点色选中底板 + 实底徽章 |
| D8 | 输入框 | 无描边 fillDefault 底板 + 常驻标签，聚焦时抬起 |
| D9 | 字号 | 控件 13 / 阅读正文 14 |
| D10 | 字体 | 系统字体，不打包 Web 字体 |
| D11 | TDesign | 直接移除，不分阶段 |
| D12 | token 命名 | `--uiCamelCase` |
| D13 | 移动端对话框 | 底部弹层 |
| D14 | 轻量前端 token | 与桌面端共用同一套语义 token |
| D15 | 键盘焦点 | 只改底板，不加内部 2px 指示 |
| D16 | 选中徽章 | 中间调实底 + `#18181B` 字 |
| D17 | 菜单行高 | 34 |
| D18 | 主按钮 | `#D02E19` 白字（5.14） |
| D19 | 深色菜单叠在节点上 | 只靠 e2 阴影分开，不加发丝边 |
| D20 | 危险色 | 接受 12° 危险色，靠永不实心 + 必带图标与品牌色区分 |
| D21 | v1.1 取值 | 阴影（含输入框聚焦用 eNode）、材质 alpha、浅色遮罩、进入 / 退出曲线与字体栈以实现为准 |
| D22 | 弹簧动效 | 只用于新内容到达，回弹只作用于 transform（§9.3） |
| D23 | 字号 token | `--uiFont*` / `--uiLine*` 乘 `--uiFontScale`，组件不写裸字号 |
| D24 | 顶层浮层 | `--uiZPopover` 2050、`--uiZNotification` 2100 |
| D25 | Coda 卡牌与悬浮按钮 | 卡牌悬停上浮、悬浮按钮悬停放大 1.08 是原则 4 仅有的例外；多选与拖放目标用 2px 品牌色选区环（§11.6） |
| D26 | 对话框形态 | 普通对话框与确认框为宽 300 的纵向排版卡片，高度随内容（§11.3） |
| D27 | 对话框间距与移动端断点 | 标题到正文 12；底部弹层与移动端菜单行在 ≤ 640px 启用，三端统一 |
| D28 | 弹簧曲线 | 只保留一条 `--uiEaseSpring` = `cubic-bezier(0.34, 1.56, 0.64, 1)` |
| D29 | 浅色遮罩 | 三端统一 `rgba(15,15,18,0.36)` |
| D30 | 工作窗形态 | 与对话框同一套竖向卡片语言，宽 420 / 520 / 600；只有画布 / 视口类窗口（浏览器面板、3D 场景编辑器、全景查看器、全屏预览与全屏编辑）保留宽幅 |
| D31 | 工作窗分类栏 | 一行等宽图标分类，选中只换底板不加阴影；设置中心合并为六类，内容区不显示滚动条 |
| D32 | Work 首页入口 | 取消底部 Dock 与「项目」对话框，左下角用户按钮合并用户、互联与设置，素材库与模块移到右下角竖排（§11.8） |
| D33 | Work 标记 | 圆角方块实心色块（textPrimary），内含终端提示符与节点图融合的抽象图形（bgCanvas）：`>` 的三个顶点是节点，光标下划线是连到节点的连线；与 Coda 中性头像成对，形状属于插画，不受圆角四档约束 |
| D34 | Work 项目卡片 | 悬停上浮 6 与 Coda 卡牌同属原则 4 的例外，只用于 Work 首页；取消原先的 3D 倾斜与高光 |
| D35 | 项目展示 | 默认排列（瀑布流），可切到跟随指针连续滑动的幻灯片；封面比例按目录名固定，换取加载时版面不跳 |
| D36 | 官网展示档 | 官网（`apps/site`）允许超出字号八档的展示字号与分区间距，token 只用于官网（§11.9）；应用内仍以 display 28/36 为最大字号 |
| D37 | 官网以下载为主线 | 官网面向没用过产品的人：首屏直接给下载入口，品牌形象占视觉中心，取消模式分屏；实心主按钮只给“下载”与“运行”两类动作（§11.9） |

## 17. 实施现状

| 项目 | 位置 |
|---|---|
| 完整 token、Element Plus 映射与全局无外框覆盖 | `apps/desktop/web/src/assets/main.scss` |
| 轻量前端 token 与原生控件样式 | `apps/sso/web/src/style.scss` |
| 节点颜色变量写入 | `packages/nodeScaffold/src/nodeSkeleton.vue`（`--uiNode*` 四个变量） |
| 节点编号与 `nextNodeSerial` | `apps/desktop/web/src/pages/workspace/panels/canvas/index.vue`、`components/canvasMenu.vue` |
| 动效工具 | `apps/desktop/web/src/pages/home/dockMotion.ts`（`reducedMotion()`）、`apps/desktop/web/src/components/bot/modeMotion.ts`、`apps/desktop/web/src/lib/easedFollow.ts`（指针跟随） |
| 悬浮按钮 | `apps/desktop/web/src/assets/main.scss` 的 `.floatButton`，位置由各组件决定 |
| Work 首页 | `apps/desktop/web/src/pages/home/`：`homeHero`、`projectCarousel`、`projectGrid`、`projectCard`、`homeRail`；Work 标记 `components/bot/workMark.vue` |
| 已删除的设置 | 主题色色块与取色器（D2）、圆角滑杆（D3）；保留连线颜色模式（不使用 / 跟随主题 / 自选） |
| 已移除的依赖 | TDesign 与 `--td-*` 映射（D11） |
| 图标 | `@tabler/icons-vue` |
| 卡片对话框 | 全局样式让 `.el-dialog`（除 `.is-fullscreen` 与 `.wideDialog`）与 `.el-message-box` 成为竖向卡片；头部徽章 `.dialogBadge[data-tone=danger\|warning\|success\|info\|brand]`、副标题 `.dialogSubtitle`、单段说明 `.dialogMessage`、按钮包裹 `.dialogActions`。确认框的类型图标自动变成顶部徽章。SSO 用 `.dialogSurface`（300）/ `.editorDialogSurface`（520）与同名徽章类 |

## 18. 已知偏差

以下是实现与本规范不一致、尚未修正的地方。修正时改代码，不改规范；确需改规范的，先在 §16 记决策。

| 偏差 | 位置 | 规范 |
|---|---|---|
| `modeMotion.ts` 的收拢曲线 `exit` 为 `cubic-bezier(0.4, 0, 0.9, 0.3)`，与 `--uiEaseExit` 不同 | `components/bot/modeMotion.ts` | 读取 `--uiEaseExit`（§9.4） |
| Coda 界面写死的时长：卡牌 420–480ms、分组展开错峰 40ms、模式选择页 620–720ms、`dockMotion.ts` 弹窗 720 / 520ms、扫光 2s、呼吸 1.2s | `components/bot/`、`pages/home/dockMotion.ts` | 收敛为 `--uiDuration*`；循环动效（扫光、呼吸）可加专用 token |
| 全屏层级写死：模式层 1000、模式开关 1001、模式选择页 1500、页面展开遮罩 3000，输入区内部 12 / 13 | `components/bot/`、`messageInput.vue`、`dockMotion.ts` | 在 §8 增加模式层档位后替换；组件内部只用 0 / 1 / 2 |
| `modeSwitch.vue` 未单独处理减弱动效（依赖时长 token 归零，但其中一条曲线时长写死） | `components/bot/modeSwitch.vue` | §9.5 |
| 组件内裸圆角约 110 处（6 / 5 / 4 / 3 / 10 / 14px 等），以及 `calc(var(--uiRadiusSm) * 1.25)` 一类派生值 | 主要在 `packages/nodes`、`packages/nodeShared` 与桌面端设置面板 | 只用四档 token（§6） |
| 组件内裸色值约 60 处 | 主要在 `packages/nodeShared` 音乐组件、3D 灯光组件 | 只用语义 token（§15.1） |
