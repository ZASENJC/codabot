# 本地测试与桌面落地

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

## 临时副本

- **默认测试方式：本地副本 + 会话内临时进程**：需要实机运行验证时，默认在仓库外的系统临时目录建立当前工作树的本地副本，在副本内另起临时测试进程完成验证，不改动主工作树、不碰已安装的桌面 APP 与其数据。副本只用于本次验证，不在副本里改代码；需要修改时回主工作树改完，再同步到副本复测。步骤：
  1. `git worktree add --detach <临时目录>`，再把本会话的未提交改动同步过去（`git diff HEAD --binary | git -C <副本> apply`，新增的未跟踪文件另行复制）。
  2. 在副本内执行 `bun install --frozen-lockfile`；`build/` 不入库，插件有改动时执行 `bun run dev:plugins`，否则可从主工作树复制 `build/`。副本使用独立的 Cargo `target/`，首次启动会完整编译。
  3. 在副本内执行 `bun run dev`：数据默认落在 `<副本>/.tauriDev/`，账号、网关与工作台默认连线上服务；Vite 与网关端口随机分配，开发构建的 bundle ID 按数据目录加后缀，可与已安装的 APP 和主工作树的开发进程同时运行。
- **退出即清理**：验证结束（含失败或中断）后，在同一会话内：
  1. 测试中写入过系统钥匙串（登录账号、保存供应商密钥、开启局域网 HTTPS 等）时，先在应用内退出登录、删除供应商或关闭对应功能，清掉这些条目（删除数据目录不会带走钥匙串）。
  2. 结束本次启动的整个进程树（`bun` 开发脚本、Vite、`cargo run` 与 `coda-desktop`、其子进程），按 PID 核对已全部退出。
  3. 删除副本（`git worktree remove --force` 并 `git worktree prune`，连同其中的 `.tauriDev/`、`target/`、`node_modules/`）与其他残留文件。
  - 只清理本次会话创建的进程、路径与钥匙串条目，不动其他会话或用户自己的；清理失败时如实列出残留项。
- **账号与隔离**：账号测试使用线上 SSO；验证目标或用户要求隔离环境时另起独立环境，不影响生产数据。默认不在本地安装或部署 Web 服务和 S3。只改文档或 `apps/lite`、`apps/site` 时按各自方式验证（类型检查、构建或已授权的生产发布）。

## 构建安装与清理

- **构建安装只在明确要求时执行**：用户主动要求构建、安装或重新安装桌面 APP 时才执行，不在收尾时主动询问。
  - **构建前核对工作树**：对照 `git status`（含暂存区），存在不是本会话产生的未提交改动时不构建，列出这些文件说明原因，由用户决定；用户仍要求构建时，避免覆盖其他会话成果或中断其正在运行的任务。
  - **构建流程**：停用并删除本项目已安装的桌面 APP，用当前工作树完整构建（`bun run build:desktop`，可用 `CODA_APP_PRODUCT=work|harness|science` 指定独立 App）、安装并启动，验证应用启动、页面和受影响的关键功能。
  - **与发布版配置一致（支持后续直接升级）**：显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`、`CODA_DESKTOP_GATEWAY_ORIGIN`、`CODA_DESKTOP_WORKBENCH_ORIGIN` 为上述三个线上地址（OIDC issuer 为 `<SSO Origin>/oidc`，`/sso/` 只是页面路径，不能作为 Origin）；保留主更新源 `CODA_DESKTOP_UPDATE_URL=https://dl.codabot.app/desktop` 与官方更新签名公钥 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`（`desktopConfig.ts` 默认从 `updateKeys.json` 读取，除非用户明确要求隔离测试否则严禁置空）；Android 真机安装同样以 `androidRelease=1` 使用维护者私有发布密钥签名。
  - 已有同提交正式发布归档时，优先安装该归档并同步 `self-extraction/<hash>.tar` 补丁基线。
  - 桌面安装版的 Work 工作台按应用版本号从主更新源下载；该版本尚未经 `publishRelease.ts` 发布时没有工作台包，验证工作台改用 `bun run dev` 或 `dev:desktop`，不得为此改动验签或更新源。
  - 安装结果才是最终版本；联调用的本地副本与临时进程按上文清理，不作为安装版本。
- **清理范围**：只限已核实属于本项目的本地 APP、容器和可重新生成的构建产物；保留数据库、项目、素材、凭据、配置及持久数据卷，不清理其他项目或共享资源，必要时先备份。
- **macOS 应用与 DMG 卷名**：Coda Bot 为 **Coda Bot**（`Coda Bot.app`、`macos-arm64-CodaBot.dmg`）；独立 App 为 **Coda for Work**（`Coda for Work.app`、`macos-arm64-CodaForWork.dmg`）、**Coda Harness**（`Coda Harness.app`、`macos-arm64-CodaHarness.dmg`）与 **Coda for Science**（`Coda for Science.app`、`macos-arm64-CodaForScience.dmg`），安装于 `~/Applications/` 或 `/Applications/`。
