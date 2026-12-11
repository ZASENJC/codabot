# 模块分屏与独立窗口（`moduleSplit`）立项设计

> 状态（2026-12-11）：立项设计定稿（同日用户审核：§8 Q1–Q5 均按推荐；项目占用改为按模块分槽、放开画布与 Science 同屏）。MS0–MS3 已在立项分支 `plan/moduleSplit` 全部实现（记录见 §4.4–§4.6），未合入 `dev`、待三端实机验收（本机无桌面环境，只做了类型检查、Rust 编译检查与布局纯函数脚本验证）。
> 权威边界：全仓红线服从 [`AGENTS.md`](../AGENTS.md)；视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)（一级入口导航轨 D56、Harness 排版 D70、无描边 / 无控件阴影）；模块包宿主接口版本规则服从 [`packages/contracts/src/desktop.ts`](../packages/contracts/src/desktop.ts)。

---

## 1. 背景与目标

### 1.1 用户需求

在桌面客户端的总侧边栏（左侧一级入口导航轨 `modeSwitch`）里，可以把某个模块直接拖出来：

1. **拖到窗口外** → 该模块在**单独窗口**中显示；
2. **拖到页面里** → 与当前页面**分屏**显示，支持**左右 / 上下**两种方向，分区的**宽度 / 高度可拖动调节**。

这是前端底层能力：一次做好布局容器、拖放、分区尺寸与跨窗口通道，各模块（Coda、Work、Harness、Science、News）只做少量适配即可接入。

### 1.2 现状（2026-12-11 对照源码核实）

| 现状 | 位置 | 对本立项的意义 |
| --- | --- | --- |
| 一级入口导航轨只能点击切换，无拖动 | [`modeSwitch.vue`](../apps/desktop/web/src/components/bot/modeSwitch.vue) | 拖动起点 |
| 各模块页面已**各占一层并在后台保活**（页面记忆），每层 `<router-view :route>` 渲染自己保存的路由；Coda 页（`botMode`）常驻 | [`App.vue`](../apps/desktop/web/src/App.vue) `moduleLayers` / `workspaceLayerRoute`；规则集中在 [`modeRoute.ts`](../apps/desktop/web/src/lib/modeRoute.ts) 的 `kept*Route` | **分屏可以直接复用**：多个层本来就同时挂载，分屏只是把「后台隐藏」改成「可见并放进分区矩形」 |
| 「当前一级入口」由唯一的哈希路由决定（`onCoda` / `onHarness` / `appMode`），离开守卫、后台保留、项目占用释放都按「从哪个入口去哪个入口」判断 | `modeRoute.ts`、[`router/index.ts`](../apps/desktop/web/src/router/index.ts) | 分屏后同屏可见多个入口，这套规则要改成「哪些模块在屏上」 |
| 服务端项目占用按**目录**记录（谁持有哪个目录），但前端 `projectLease` 每个页面**只有一个槽位**（单个 `active`）：领取新目录时会先停掉上一个目录的续约。画布工作台与 Science 都经它领取，所以切到 Science 时画布要先保存并释放、切回再领回 | [`projectLease.ts`](../apps/desktop/web/src/lib/projectLease.ts)、`modeRoute.ts` | 同屏时两个模块会互相挤掉占用，前端要改为按模块分槽（§3 MS-D9） |
| 外壳只有一个 `main` 窗口；macOS / Windows 注入自绘窗口外观（`macChrome.js` / `winChrome.js`），关闭主窗口是隐藏到托盘 | [`shell/src/window.rs`](../apps/desktop/shell/src/window.rs) `buildMainWindow` | 独立窗口要在外壳新增多窗口管理 |
| 外壳未关闭 Tauri 原生拖放（`dragDropEnabled` 默认开启，`forwardFileDrop` 转发文件拖入） | `window.rs`、`tauri.conf.json` | Windows 上 WebView 内 HTML5 `drop` 事件不触发，**拖动必须用指针事件自实现**，不能用 HTML5 DnD |
| 跨模块交接全是同一页面内的 `ref`（`pendingHarnessDirectory`、`pendingScienceDirectory`、`pendingBotFile`、`pendingHarnessPulseTarget` 等），Coda 操作画布经同页面内的 `currentWorkspaceControl()` | [`appMode.ts`](../apps/desktop/web/src/lib/appMode.ts)、[`mcpControl.ts`](../apps/desktop/web/src/lib/mcpControl.ts) | 模块进了独立窗口后，这些交接要经跨窗口通道转发 |
| 模块内部按视口写布局：`position: fixed`（Harness 6 / Science 7 / Work 7 / News 3 / Coda 9 处）、`100vw/100vh` 与 `innerWidth/innerHeight`（合计约 75 处）、`window` 级 `keydown`（约 21 处） | `packages/{harness,science,workbench,news}`、`components/bot` | 分区后视口 ≠ 模块可用区域，需要逐处审计（MS1） |

### 1.3 适用范围

- **只做桌面 Coda Bot（Windows / macOS / Linux）**。线上 Web 只显示 Coda、移动端与独立 App（`isStandaloneApp`）都没有一级入口栏，不做。
- 远程接力窗口（`remote=1`）同样适用，独立窗口加载同一远端地址。

---

## 2. 交互设计

### 2.1 从导航轨拖出

- 在导航轨入口上**按住并移动超过 6px** 进入拖动（点击行为不变）；入口原位变半透明，指针下跟随一个**模块 Mark 胶囊**（玻璃材质，与导航轨同一套）。
- 拖动过程中：
  - 指针**在窗口内** → 指针所在分区显示**落点预览**（见 2.2）；
  - 指针**离开窗口** → 胶囊旁显示「在新窗口打开」，松手即开独立窗口（Coda 不可拖出，见 MS-D4）；
  - `Esc` 或拖回导航轨上松手 → 取消。
- **不依赖拖动的等价入口**（无障碍与触控板用户）：入口右键菜单 / 键盘菜单键提供「向右分屏」「向下分屏」「在新窗口打开」「退出分屏」。

### 2.2 落点与分屏方向

指针所在分区按位置分五块落点，用**品牌淡蓝半透明面**预览将要占据的区域（无描边、无阴影）：

| 落点 | 命中范围 | 结果 |
| --- | --- | --- |
| 左 / 右 | 分区左右各 25% 宽 | 左右分屏，新模块在该侧，默认各占 50% |
| 上 / 下 | 分区上下各 25% 高 | 上下分屏，新模块在该侧 |
| 中 | 其余中间区域 | 替换该分区的模块（被换下的模块回到后台保活，与现在切入口一致） |

- 拖入的模块若**已经在另一个分区**：视为移动（原分区关闭、兄弟分区补满）。
- 拖入的模块若**已在独立窗口**：先把它从独立窗口收回（独立窗口关闭），再放入分区。

### 2.3 分隔条与尺寸调节

- 分区之间留 **6px 间隙**露出窗口底色，间隙本身就是分隔条（不画线）；悬停或拖动时间隙中央出现短胶囊把手，光标变 `col-resize` / `row-resize`。
- 拖动调节比例；**双击**恢复等分；键盘聚焦分隔条（`role="separator"`，带 `aria-valuenow`）后方向键每次 2%，`Shift` 加方向键 10%。
- 每个模块声明**最小尺寸**（默认宽 360 / 高 280，Work 画布与 Harness 三栏更大，见 MS1 审计结果），拖到最小值即停；窗口缩小到放不下时按比例压缩，仍放不下则自动收起最后加入的分区（提示「窗口太小，已退出分屏」）。

### 2.4 活动分区

- 同屏只有一个**活动分区**：在分区内按下指针或焦点进入即成为活动分区。导航轨高亮、`⌘1…⌘5` 等应用快捷键、菜单命令（设置、查看快捷键等）都作用于活动分区。
- 分屏时点导航轨入口：该模块已在某分区 → 激活那个分区；不在屏上 → 替换活动分区的模块（与单屏时的「切换」一致）。
- 非活动分区**不加遮罩、不变暗**，照常运行与刷新；只是不接收应用级快捷键。

### 2.5 分区操作

每个分区顶部中央在**悬停时**浮出一个小把手（模块 Mark + 「⋯」），符合「一行状态 + 少量图标、次要操作进菜单」的侧栏规范：

- 拖动把手：把分区拖到别的落点（交换 / 改方向 / 拖出窗口变独立窗口）；
- 「⋯」菜单：最大化（暂时单屏，再点恢复）、交换位置、在新窗口打开、关闭分区。

### 2.6 独立窗口

- 只显示该模块：无导航轨、无 Coda 页、无更新提示与设置引导；标题为模块名（如「Coda Harness」）。
- 关闭独立窗口 = 模块**回到主窗口后台**（不在主窗口自动显示）；导航轨上该入口带一个小点表示「在独立窗口中」，点击则把那个窗口带到前台。
- 主窗口关闭仍是隐藏到托盘；退出应用时所有窗口一并关闭。

---

## 3. 已定方向（`MS-D1` ～ `MS-D12`，供审核）

| 编号 | 议题 | 方向 |
| --- | --- | --- |
| `MS-D1` | 布局模型 | 主窗口的布局是一棵**二叉分割树**：叶子 = 一个模块分区，内部节点 = 方向（`row` 左右 / `column` 上下）+ 比例。单屏就是只有一个叶子。新增 `lib/moduleLayout.ts` 作为唯一真值，持久化到本页 `localStorage`（与 `coda.appMode` 同级，不写服务端设置） |
| `MS-D2` | 渲染方式 | **复用现有模块层**：`App.vue` 的各层不再在「前台全屏 / 后台隐藏」之间二选一，而是按布局树计算出的矩形绝对定位；不在树里的层照旧后台保活。层元素始终保持同一套定位与包含块，避免在 WebKit 中反复切换 `display` / 层叠上下文导致失绘（`App.vue` 现有注释所述问题） |
| `MS-D3` | 路由 | 浏览器哈希路由 = **活动分区**的路由；其余分区各自持有已保存路由，经 `<router-view :route>` 渲染（现有机制）。激活另一个分区就是 `router.replace` 到它保存的路由，且这一次导航**跳过离开守卫与后台卸载**（两边都在屏上，谁也没有离开） |
| `MS-D4` | Coda 页 | Coda（`botMode`）可以参与分屏，但**不能拖出独立窗口**：它是产品主体，承载 MCP 控制、Bot 运行与全局交接，留在主窗口。分屏时不播放圆形揭开动画 |
| `MS-D5` | 拖动实现 | **指针事件 + 指针捕获**自实现（`pointerdown` → 阈值 → `setPointerCapture`），不用 HTML5 DnD（Windows 上 Tauri 原生拖放会吞掉 `drop`）。松手时指针坐标在窗口外即判定「拖出窗口」，并把屏幕坐标交给外壳作为新窗口位置 |
| `MS-D6` | 分区内的视口语义 | 分区容器建立包含块（`contain: layout paint` 一类），使模块内 `position: fixed` 相对分区定位；对每个分区单独设置 `--modeSwitchRailOffset`（只有贴左边的分区留出导航轨）、`--windowInsetTop`（只有贴顶的分区避让交通灯 / 窗口按钮）与新的 `--paneWidth` / `--paneHeight`。弹窗、气泡等传送到 `body` 的浮层仍覆盖整个窗口 |
| `MS-D7` | 模块宿主接口 | 给 Harness / Science / News / Work 宿主接口新增可选的**分区上下文**（是否活动分区、分区尺寸、分区内根元素），各接口版本号加一，模块包随之重新下载。模块据此把 `innerWidth`、视口媒体查询改为分区尺寸 / 容器查询，把 `window` 级快捷键限定在活动分区 |
| `MS-D8` | 独立窗口实现 | 外壳新增模块窗口（标签 `module-<id>`，每个模块最多一个），加载 `/?desktop=1&window=<id>#<路由>`；沿用主窗口的导航策略、自绘窗口外观注入与文件拖入转发。前端在 `window=<id>` 时进入「单模块窗口」形态（与独立 App 同类，但运行时判定），只挂该模块 |
| `MS-D9` | 项目占用 | 服务端已按目录记录占用，只改前端：`projectLease` 从单槽位改为**按持有方分槽**（`work` 画布、`science`），各自续约与释放；同一目录被两方同时打开时按引用计数共用一份服务端占用，最后一方释放才真正释放。随 MS0 落地，画布与 Science 可同屏。独立窗口本来就是另一个客户端（各自 `clientId`），不受此限 |
| `MS-D10` | 跨窗口通道 | 新增本机跨窗口消息通道（页面 → 本机服务 → 外壳 → 目标窗口，复用外壳现有的 `dispatchProtocol` 投递）。承载：跨模块交接（`pending*` 系列）、设置变更后重新拉取、聚焦窗口、收回模块。不依赖 `BroadcastChannel`（多个 WebView 是否共享不在保证范围内） |
| `MS-D11` | 模块迁移的状态 | 模块从主窗口进入独立窗口 = 在新窗口**重新打开**：先走该模块现有的离开流程（画布保存、释放占用、确认放弃未保存文档），再在新窗口加载。模块已持久化的状态（会话、工程、草稿缓存、页面记忆路由）续上；纯内存状态（滚动位置等）不保证保留 |
| `MS-D12` | 视觉 | 落点预览用品牌淡蓝半透明面；分隔条是间隙不是线；把手与拖动胶囊用导航轨同款玻璃材质；不加描边、外环与控件阴影；减弱动态效果时去掉过渡 |

### 3.1 不做的事（本立项范围外）

- 线上 Web、移动端、独立 App 的分屏或多窗口。
- 同一模块同时开两份（例如两个 Harness 分区或两个 Harness 窗口）。
- 独立窗口内部再分屏（独立窗口固定单模块；以后需要再议）。
- 跨窗口拖动模块内部的对象（会话、节点、文件）。
- Work 画布独立窗口放在最后一期（MS3），见 §5。

---

## 4. 实现要点

### 4.1 前端新增 / 改动

| 位置 | 内容 |
| --- | --- |
| `lib/moduleLayout.ts`（新） | 布局树、活动分区、增删 / 移动 / 交换 / 最大化、比例约束、持久化与恢复（恢复时剔除已不可用的模块）；独立窗口登记表（哪个模块在哪个窗口） |
| `components/layout/paneTree.vue`、`paneDivider.vue`、`paneGrip.vue`、`dropOverlay.vue`（新） | 递归计算分区矩形（不直接包裹模块层，模块层仍在 `App.vue` 平铺，避免重挂载）、分隔条、分区把手、落点预览 |
| `lib/moduleDrag.ts`（新） | 指针拖动状态机：起拖阈值、命中分区与落点、窗口外判定、取消 |
| `App.vue` | 层的类名由「前台 / 后台」改为按布局树得到的矩形；Coda 层同样纳入；单模块窗口形态只渲染一层 |
| `modeRoute.ts` / `router/index.ts` | 「在屏上」取代「当前入口」：`workPageStaysInBackground`、后台画布卸载、`keep*Route`、`loadingMode` 等按「目标是否已在某分区」判断；分区间激活走免守卫路径 |
| `modeSwitch.vue` | 拖动起点、右键菜单、「在独立窗口中」小点、活动分区高亮 |
| `appShortcuts.ts` / `menuCommand.ts` | 快捷键与菜单命令发往活动分区；新增可改键的「关闭分区」「在分区间切换焦点」 |
| `lib/windowBus.ts`（新） | 跨窗口消息收发与 `pending*` 转发 |

### 4.2 外壳与本机服务

- `shell/src/window.rs`：抽出窗口构建的公共部分（导航策略、外观注入、文件拖入），新增 `openModuleWindow(id, route, position)`、`focusModuleWindow`、`closeModuleWindow`；模块窗口关闭事件通知主窗口收回；窗口位置与尺寸按模块记住。
- 本机服务新增 `/api/desktop/window/*`（打开、聚焦、关闭、发消息），只接受本机桌面页面调用（沿用现有 `x-coda-desktop` 校验）。
- macOS 菜单（`macMenu.rs`）的命令发往当前聚焦的窗口。

### 4.3 模块适配（MS1 审计清单）

对 `packages/{harness,science,workbench,news}` 与 `components/bot` 逐处检查：`position: fixed` 是否该相对分区、`100vw/100vh/innerWidth/innerHeight` 改为分区尺寸、视口媒体查询改容器查询、`window` 级 `keydown` 限定活动分区、`ResizeObserver` 是否观察到分区尺寸变化。审计结果和每个模块的最小尺寸写回本文档。

---

### 4.4 MS0 实现记录（2026-12-11）

- `lib/moduleLayout.ts`：布局树、几何计算（含最小尺寸约束）、`sharesScreen` 判定与本页持久化（`coda.moduleLayout`）；`lib/moduleSplit.ts`：`splitWith`、`activatePane`、导航后插入 / 替换分区、无可显示页面时去掉分区、启动时恢复布局；`components/layout/paneDividers.vue`：分隔条。
- `modeRoute.ts`：`staysOnScreen`（画布 `workPageStaysInBackground`、Science 宿主新增可选 `staysOnScreen` 据此跳过离开守卫）、`closePane` / `exitSplit`（先把分区设为活动分区，再按单屏规则离开）、各 `leave*` 先关闭对应分区；`workspaceInBackground` 把「Coda / Harness 在分区里」也算作在 Coda / Harness，新增 `canvasOnPane`、`canvasMounted`。
- `projectLease.ts`：`work` / `science` 两个槽位；失去占用事件带 `directory` 与 `owner`，画布与 Science 只处理自己目录的事件。
- 激活分区目前只靠在分区内按下指针（焦点进入、分区间切换焦点的快捷键留到 MS1）；窄分区内的视口假设（`innerWidth`、视口媒体查询）未改，留到 MS1 审计。
- 同日补：分屏时导航轨单独占左侧一列（与单屏一致，不再叠在分区上）。分区从导航轨右缘 + 12px 起排，左下角用户按钮由 `App.vue` 在导航轨列单独挂一份，分区里的那份隐藏。

### 4.5 MS1 实现记录（2026-12-11）

- **拖动**（`lib/moduleDrag.ts`、`components/layout/dropOverlay.vue`）：导航轨入口与分区把手按住移动超过 6px 起拖，拖动胶囊（玻璃材质 + 模块 Mark + 说明文字）跟随指针。
  - 落点按 §2.2 计算：在导航轨列上松手取消；指针离开窗口时，非 Coda 模块在新窗口打开。
  - 拖动结束后 400ms 内的 click 被吞掉，不会误触发切换。拖动期间各分区与 iframe 不接收指针，`Esc` 取消。
- **与设计不同的一处**：已在分区里的模块拖到另一分区的「中」落点时**交换两个分区**，而不是关闭原分区。拖到「左 / 右 / 上 / 下」落点才按 §2.2 移动。
- **分区把手**（`components/layout/paneGrips.vue`）：分区顶部中央悬停浮出。拖动把手移动分区，单击激活分区，「⋯」菜单提供最大化 / 恢复、交换位置（与兄弟分区）、在新窗口打开、关闭分区。
  - 最大化只改几何：其余分区仍在布局树里，切换入口或该模块离开布局时自动恢复。
- **最小尺寸**（`paneMinSize`）：

  | 模块 | 最小宽 × 高 |
  | --- | --- |
  | Coda | 360 × 400 |
  | Work | 520 × 400 |
  | Harness | 400 × 360 |
  | Science | 400 × 420 |
  | News | 360 × 320 |

  放不下新分区时提示「窗口太小，放不下新的分区」。窗口缩小到放不下时，逐个收起最后加入的非活动分区，提示「窗口太小，已收起部分分区」或「已退出分屏」。
- **活动分区**：分区内按下指针，或用键盘（Tab）把焦点移进分区时激活；页面脚本自己聚焦不算。
  - 新增全局快捷键 `F6` / `Shift+F6`（在分区间移动焦点）与「关闭当前分区」（默认不绑定），只在分屏时匹配按键。
- **分区上下文**（`@coda/contracts/pane` 的 `PaneContext`）：四个宿主接口新增可选 `pane`（`isActive` / `isVisible` / `size` / `origin` / `narrow`），接口版本 Work 9、Harness 7、Science 6、News 2。
- **模块审计**（单屏时行为不变）：
  - 分区为 `container: codaPane / size`：`vw` / `vh` 改为 `cqw` / `cqh`（无容器时回落到视口）。视口媒体查询改为单屏时仍用媒体查询（`:where(:root:not(.moduleSplit))`）、分屏时用 `@container codaPane`。
  - 按 `innerWidth` 判断的窄屏布局（Harness 三栏、News、Work 浮动 Agent、任务日志等）改按分区尺寸与原点计算。
  - 渲染、轮询、媒体播放与已读标记按「在屏上」（`isVisible`）判断。页面快捷键与菜单命令只在活动分区（`isActive`）响应。
  - 已知遗留：News 的 Agent 脉冲条按 `host.appMode === "harness"` 隐藏正在运行的条目，分屏且 Harness 在非活动分区时不会隐藏（News 宿主接口暂无「Harness 在屏上」字段）。

### 4.5.1 Linux 虚拟显示实测（2026-12-11）

在 `coda-linux-build:1.4.4` 一次性容器里，用 Xvfb（1600×1000，无窗口管理器）+ `bun run dev` 跑起本分支，用 xdotool 操作、截图确认。

**确认可用**：
- 分屏时导航轨单独占左列，分区从导航轨右边起排，不叠在内容上。
- 入口右键「向右分屏」；从导航轨拖到分区下半部形成三个分区，有落点预览与拖动胶囊。
- `Esc` 取消拖动；拖动分隔条调宽。
- 分区把手悬停浮出，「⋯」菜单可最大化。
- 入口右键「在新窗口打开」：Science 在 1100×780 的独立窗口里打开，导航轨入口显示小蓝点。
- 「收回到主窗口」：窗口关闭，模块回到主窗口活动分区。
- 把 Harness 入口拖出主窗口松手，在松手处打开 Harness 独立窗口：Linux 上拖出窗口可用（至少在 Xvfb 下）。

**实测中发现并已修复**：
- 拖动时整页空白：Vue scoped 样式里写 `:global(html.x) .y` 会丢掉后半段，规则落到整个 `html` 上。
- 拖动时导航轨提示胶囊不消失。
- 鼠标点过分区把手菜单后，把手一直挂着。

macOS / Windows 与有窗口管理器的 Linux 桌面仍待实机验收。

### 4.6 MS2 / MS3 实现记录（2026-12-11）

- **外壳**（`apps/desktop/shell/src/window.rs`、`native.rs`、`macMenu.rs`、`fileDrag.rs`）：
  - 模块窗口标签为 `module-<id>`，每个模块最多一个，加载 `/?desktop=1&window=<id>#<路由>`。与主窗口共用导航策略、自绘外观、文件拖入转发与 WebView 数据目录。
  - 关闭请求先派发 `coda:window-close-requested` 交页面确认；3 秒内再次请求直接关闭。
  - 窗口关闭 / 聚焦向主窗口派发 `coda:module-window`（`closed` 带最后的普通位置尺寸）。主窗口重新导航或切换连接设备时关闭全部模块窗口。macOS 菜单命令与拖出文件发给当前聚焦的窗口。
- **本机服务**：`POST /api/desktop/window/{open,focus,close,post}` 与 `GET /api/desktop/window/list`，只接受本机桌面页面。
  - 远程连接模式下这几条路由仍在本机执行（`codaCore` 网关白名单），但前端在远程连接模式下不开放独立窗口。
- **跨窗口通道**（`lib/windowBus.ts`）：`postWindowMessage` 经外壳投递 `coda:window-message`；`callWindow` / `handleWindowCall` 在其上实现带取消的请求 / 应答。
- **单模块窗口形态**：`window=<id>` 时 `appProduct` 运行时取该模块，按独立 App 形态只挂这个模块。
  - 不挂 MCP 控制、更新检查、协议链接、桌面就绪与协作空间审批。窗口标题为模块名。
- **迁移与转交**（`lib/moduleWindows.ts`、`lib/windowHandoff.ts`）：
  - 打开独立窗口时，先走该模块的离开流程，再把 `pending*` 交接数据与当前路由（画布时带工程目录）发给新窗口。
  - 主窗口导航到已在独立窗口里的模块（含 Coda 的「在 Harness 打开」等），会带着交接数据转交给那个窗口并把它带到前台。
  - 模块的 `leave*` 在模块处于独立窗口时改为收回：先请窗口走离开流程，再关窗。
  - 设置保存后广播 `settingsChanged`，其他窗口重新拉取设置。
  - 已打开窗口的模块与位置尺寸记在主窗口本页 `coda.moduleWindows`，重启后按此恢复。自动更新前先请各窗口走离开流程并关窗，重启后再恢复。
- **MS3 Work 窗口**（`lib/workWindowControl.ts`、`mcpControl.ts`、`modeRoute.ts`）：
  - Work 窗口把自己工作台的控制状态推给主窗口。
  - 主窗口 Coda 的工作台调用（`runWorkbenchCall`）与 MCP 的读状态 / 打开工程 / 工作台调用，在 Work 处于独立窗口时经跨窗口调用交给窗口执行。
  - 窗口按与主窗口相同的规则执行：目标工程已开着就直接调用；主人正在编辑别的工程时拒绝；否则在窗口里领取占用、打开工程并进入画布。
- **限制**：
  - 远程连接模式、线上 Web、移动端与独立 App 不开放独立窗口。
  - Linux WebKitGTK 上拖出窗口的指针捕获待实测；右键菜单「在新窗口打开」始终可用。
  - 开发版与启动检查模式下，各窗口的本地存储不保证互通。
  - 切换连接设备或主窗口重新导航时，外壳直接关闭各模块窗口。主人主动切到另一台电脑前，前端会先按离开流程逐个收回窗口，主人取消就不切换（`lib/mobile.ts`）。启动时的自动同步与主窗口刷新仍是直接关闭。
- **跨窗口调用**：对方窗口收到请求后先回 `rpcAccepted`。8 秒内没收到，判定对方没响应（例如正在加载或刷新，消息丢失）。已收到的调用不限时，因为可能在等主人确认。
- **关闭确认**：窗口收到关闭请求后，页面先通知外壳「已接手」（`/api/desktop/window/close` 带 `hold: true`），走离开流程期间重复点关闭不会强制关窗；主人取消时撤销（`hold: false`）。页面没有接手时，3 秒内第二次关闭直接关窗（兜底页面卡死）。接手 120 秒后仍未关窗，同样恢复兜底规则。
- **自动更新**：主窗口先请各独立窗口走离开流程，窗口留着、随应用重启关闭，重启后按登记恢复。同意更新后 3 分钟内应用没有重启，视为这次更新没走完，恢复正常的窗口登记。

## 5. 分期

| 阶段 | 内容 | 验收 |
| --- | --- | --- |
| **MS0 分屏底座** | 布局树与持久化、`App.vue` 分区渲染、活动分区与路由规则、分隔条拖动与键盘调节、最小尺寸、入口右键菜单的「向右 / 向下分屏」「关闭此分区」「退出分屏」（先不做拖动）、项目占用按模块分槽 | 任意两个模块左右 / 上下分屏可用、比例可调并在重启后恢复；切入口、页面记忆、画布后台保留行为与现在一致 |
| **MS1 拖动与模块适配** | 导航轨拖出、落点预览（左 / 右 / 上 / 下 / 中）、分区把手（移动、交换、最大化、关闭）、多级分屏（最多 4 个分区）、§4.3 模块审计与宿主接口分区上下文（各接口版本加一） | 五个落点都可用；各模块在窄分区内布局正常、快捷键只作用于活动分区 |
| **MS2 独立窗口** | 外壳多窗口、单模块窗口形态、跨窗口通道与 `pending*` 转发、设置同步、拖出窗口 / 拖回收回、导航轨状态点、窗口位置记忆；首期开放 Harness、Science、News | 三个模块可拖出 / 收回；从 Coda 发起「在 Harness 打开」能送达独立窗口并把它带到前台；三端外观正常 |
| **MS3 Work 独立窗口** | 把 Coda 操作画布的控制通道（`currentWorkspaceControl`、MCP 控制）改为可跨窗口；Work 首页 / 协作空间 / 画布可拖出 | Coda 在主窗口操作独立窗口里的画布正常 |

每期独立可合入 `dev`；按仓库惯例，三端实机验收由维护者完成。

---

## 6. 风险

1. **模块视口假设**（约 100 处）是工作量大头，漏改会表现为窄分区里浮层错位、弹窗定位偏移；MS1 审计逐模块签收。
2. **WebKit 失绘**：`App.vue` 已记录在 WebKit 中切换层叠上下文导致 `content-visibility: auto` 与内联 SVG 失绘；分区容器的包含块必须从挂载起就固定，不随分屏开关切换。
3. **多个 WebView 的内存**：每个独立窗口是一个新的 WebView 进程 / 实例，约多占 100–300 MB；不限制数量，但每个模块最多一个窗口。
4. **离开守卫语义变化**：「在屏上」取代「当前入口」会牵动画布保存、占用释放与协作空间放弃确认，是 MS0 最需要审查的部分。
5. **指针捕获跨出窗口**：Windows / macOS 上按住拖出窗口仍能收到指针事件，Linux WebKitGTK 需实测；不可靠时 Linux 只保留右键菜单的「在新窗口打开」。

---

## 7. 文档同步

实施各期时同步：`docs/designSystem.md`（§11.2 导航轨的拖动与右键菜单、新增分屏与分隔条规范）、`docs/moduleBoundaries.md`（宿主接口分区上下文）、`docs/docMap.md` 与 `docs/readme.md` 条目。

---

## 8. 审核结论（2026-12-11，Q1–Q5 均按推荐）

| 编号 | 问题 | 结论 |
| --- | --- | --- |
| Q1 | 主窗口最多几个分区 | 最多 4 个 |
| Q2 | 重启后是否恢复 | 分屏布局与独立窗口（含位置尺寸）都恢复，模块不可用时跳过 |
| Q3 | Work 独立窗口 | 放到最后一期 MS3 |
| Q4 | 画布工作台与 Science 同屏 | 审核时进一步确认服务端占用已按目录记录，改为把前端占用按模块分槽后放开同屏（MS-D9），随 MS0 落地 |
| Q5 | 分支 | 立项分支 `plan/moduleSplit`，Draft PR 跟踪，按 MS0–MS3 分期合入 `dev` |
