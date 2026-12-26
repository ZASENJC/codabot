# 跨平台、分支与桌面发布

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

## 构建与版本

- **桌面外壳与构建链**：桌面只使用 Tauri 2；Electrobun 用户需手动安装 Tauri 版。开发与打包入口目前在 `apps/desktop/shell/scripts/`（`dev.ts`、`build.ts`、`packageTauri.ts`、`release.ts` 等），按 `docs/nativeToolsAndRustBuildDesign.md`（R4–R5）规划迁入纯 Rust `crates/codaTask`（`cargo xtask`），迁移前的约束见[产品与 Rust 优先规则](./products.md)。
  开发态由 Vite 提供前端热更新、Rust 宿主从源码 `cargo run` 启动；完整构建组装当前平台的 Tauri 应用（macOS 同时生成 DMG）。WebView 不授予原始系统命令、更新安装或任意路径访问。
- **版本与构建档**：根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`），全仓唯一且递增。`apps/desktop/shell/tauri.conf.json` 定义基础配置，按 `CODA_APP_PRODUCT`（缺省 `"bot"`）汇总产品构建档：Coda Bot 沿用 `Coda Bot`、bundle ID `local.coda.desktop`、Cargo feature `product-bot`；独立 App 用 `local.coda.<product>`、`product-<product>` 特性裁剪（具体见 `docs/productFamily.md` 第 7.6 节）。
  各 App 统一使用 SSO 公开原生客户端 `codaDesktop`，凭据按安装目录、bundle ID 与 vault profile 隔离。

## 分支与立项

- **双分支协作与单主线**：`main` 为默认主分支与权威发布分支，只允许经本仓库 `dev` → `main` 的 PR、由代码所有者手动确认后以 merge commit 合入。`dev` 为日常开发分支，Windows、macOS、Linux、Android 共用，不建长期平台分支或平台专属仓库；本地开发代理与协作者的日常改动默认直接推送到 `dev`（受规则集保护，禁止强推与删除），独立功能按下一条走立项分支，外部贡献者的 PR 一律开向 `dev`（参与立项分支开发时开向该立项分支）。
  自动化开发代理绝不向 `main` 推送，只在用户明确要求时才开 `dev` → `main` 的 PR，不自行合并外部贡献者的 PR。
- **立项分支 `plan/<主题>`**（流程详见 `CONTRIBUTING.md`“立项分支”）：一个独立功能的立项规划与后续开发放在基于 `dev` 的专用分支 `plan/<小驼峰主题>`，一个分支只承载一个功能，并以开向 `dev` 的 Draft PR 跟踪。
  设计文档与占位代码分开提交、设计提交在前；设计经用户确认后先把设计提交（设计文档及 `docs/docMap.md`、`docs/readme.md` 条目，状态标注“规划中”）merge 进 `dev`，让在 `dev` 上开发的人与代理都能看到，占位骨架代码只留在立项分支，不得先于实现进入 `dev`。
  开发期间每次开工前（至少每周）把 `dev` merge 进立项分支；立项分支受规则集 `protect-plan` 保护（禁止强推、允许删除），已推送的提交不 rebase。按立项文档划分的阶段逐段合入 `dev`（不设预览开关，合入即默认开放），每段合入前先同步最新 `dev` 并由维护者在自有环境验证，一律以 merge commit 合入（不 squash，保留各提交供发布说明按标题归类），合并提交标题用 `merge(<主题>): …`。
  立项分支不推进版本号，全部阶段合入后删除。自动化开发代理只在用户要求时才建立、检出或推送立项分支，不自行合并立项分支的 PR。
- **开 `dev` → `main` PR 前先问版本号**：每当用户要求从 `dev` 提 PR 到 `main` 且未明确说明版本处理方式时，在创建 PR 前先告知当前版本号并询问是否需要更新版本号；若需更新，先在 `dev` 按指定阶段通过 `bun run version` 推进版本号并推送，再开启 PR。

## 依赖与平台适配

- **依赖跨平台**：新依赖须能在 Windows x64、macOS arm64、Linux x64 上安装；不兼容时换跨平台依赖、用 `optionalDependencies` + `os` 字段按平台安装，或打补丁（`patchedDependencies`），不为单个平台维护另一份锁文件。
- **差异收口**：桌面外壳的平台差异收在 `apps/desktop/shell/src/` 对应的 Rust 平台实现，业务只调用平台接口。服务端与 packages 只在系统交互处判断平台，并收在所属模块的单个函数里（能共用的放 `@coda/file` 或 `@coda/server-kit`）；前端只经 `@/lib/platform` 判断。改到已有散落分支所在模块时顺带迁移。
- **默认跨平台写法**：路径一律用 `node:path` 拼接与比较，不手拼分隔符，不假设大小写敏感；子进程用参数数组，不拼 shell 字符串。
- **Windows 验证**：改动涉及平台分支、原生辅助程序、安装器、打包脚本或新依赖时，在 Windows x64 环境运行 `bun install --frozen-lockfile`、`bun run typecheck` 与 Windows 构建，如实报告结果。

## 更新和发布

- **更新链路按平台与产品独立**：同一 R2 主源目录（`coda-updates/desktop`）内，Coda Bot 各平台读写 `stable-<平台>-<架构>-tauri-*` 前缀，独立 App 读写各自的 `stable-<product>-<平台>-<架构>-tauri-*` 前缀，互不兼容，也不覆盖 Coda Bot 文件与 GitHub `latest`；补丁基线同样按产品与平台读取。
  发布可只选部分平台，未选平台的更新文件保持不动、直接跳过该版本；部分平台发布或独立 App 发布均不设为 GitHub latest，部分平台发布不同步 GitHub 备源。
- **更新信任根**：Rust 桌面端沿用 `apps/desktop/shell/updateKeys.json` 的官方默认公钥，构建期以 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` 配置；不得用运行时参数改写，也不另建 Tauri 或工作台用的信任根。`crates/codaCore` 的验证器沿用现行 Ed25519 信封与未压缩 tar 的 SHA-256。
- **自部署发布链路**（步骤见 `docs/development.md`「发布与更新链路」）：
  - 正式发布在 `dev` → `main` PR 经审查、由代码所有者手动合入后，由维护者在自有受控机器经 `apps/desktop/shell/scripts/selfBuild.ts` 与 `publishRelease.ts` 执行；构建可由仓库管理员对指定提交提前触发（推送到 `dev` 不触发），但合入前不得公开，且不得向构建进程传入更新签名私钥与上传凭据，放行前须看过他人提交与推送的改动；合入后仅当 `main` 与该提交内容一致才可使用这批产物；不依赖 GitHub Actions 托管构建，也不在 GitHub 存放签名与发布密钥。
  - 每个平台先完成实机启动检查（`smokeLaunch.ts` / `linuxSmoke.sh`）；线上清单已是更高版本时停止。草稿 Release 带安装包与 `SHA256SUMS`，R2 传完才公开；latest 只给最高的全平台（桌面三端，Android 不计入）正式版。发布说明自动生成中英文并记录链入的 `codacli` 提交，生成失败时照常发布并标记待补。
  - GitHub Release 只带桌面与移动端安装包、Coda Harness CLI 压缩归档（`coda-cli-<CLI版本>-<平台>-<架构>.(tar.gz|zip)`，同时是 `@codabot/cli` 及其平台 npm 包的同一份已验签二进制来源）与 `SHA256SUMS`；npm 发布须经用户同意。
    `stable-*` 更新文件、`cli-<CLI版本>.sig.json`（`kind: "cli"`）与平台无关的 `workbench-<版本>.*`、`harness-<版本>.*`、`science-<版本>.*` 模块签名包只进 R2（每个版本只上传一次，先于平台清单）。

## main 合入后的文档核对

每个 PR 合入 `main` 后，模型都要核对一次文档。此步骤补查遗漏，开发时仍须同步更新文档。

1. 按合并提交去重。比较它与第一父提交的实际差异，找出影响用户操作、接口、配置、模块边界或功能入口的变化。只读相关源码、目录说明、领域文档和索引。
2. 对照最新 `dev`。已同步或无影响时不改文件、不建空提交。若后续开发已改变行为，保留新说明，不能用旧版本覆盖。合入不代表已部署或通过实机验收。
3. 只在 `dev` 补齐确认的遗漏，核对命令、链接、锚点与源码，提交正文注明来源 PR、验证结果和限制。涉及强制规则须先走[规则变更审查](./review.md#规则变更)，不得借同步新增约束。不得直接写入 `main`、升版或触发发布。
4. 只有确认无需改动，或必要的文档补丁已提交并核实到达远端后，才标记该合并已处理。未完成的留待下次补查。
