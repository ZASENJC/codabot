# 0.2.9 整合与验收

## 版本边界

| 对照点 | 覆盖范围 |
| --- | --- |
| [v0.2.9 预发布包](https://github.com/ZASENJC/codabot/releases/tag/v0.2.9) · `07b8c062` | [#113](https://github.com/ZASENJC/codabot/pull/113) 整合到 dev，`d7001899` 升版后由 [#114](https://github.com/ZASENJC/codabot/pull/114) 合入 main。 |
| [后续修复 #115](https://github.com/ZASENJC/codabot/pull/115) · `cacbd4d7` | [Windows 标题栏消息](https://github.com/ZASENJC/codabot/commit/b6c018aefa5df97a995a381122f8230412e06fd3)、[Excel 深色网格与主题重绘](https://github.com/ZASENJC/codabot/commit/0b08bb55b83ebc84650038b73b8ab34620a4a5d4)和 [Coda 首页切换思考强度时的闪屏修复](https://github.com/ZASENJC/codabot/commit/30aae157680b4b7728cd7c79a3f9cd2a09b5cc35) 已合入 `main`。原 v0.2.9 预发布包不含这三项修复。 |

复现问题时同时记录提交号和运行方式。仅看 `package.json` 的版本号无法区分两组代码。可用 `git log --oneline d7001899..HEAD` 查看当前分支相对该版开发基线的新增提交。

## 验收范围

Windows 上已通过 Rust 工作区检查（排除 Linux 专用助手）、Clippy、前端类型和生产构建、537 条路由清单校验。已在临时文件验证文档读写与保存冲突，模拟 Codex 首次线程认领和 News 未读状态交接。仍需跨平台安装升级、真实 VPS、远控多屏、模型与云端联调验收。

Windows 开发版已复测主窗最小化、最大化、还原与关闭隐藏，以及 Excel 深浅色切换和原件哈希。复测范围不含独立模块窗口、只读附件预览与安装包。

首页切档在 Windows 隔离浏览器中使用桌面前端生产构建验证。模拟延迟保存和 HTTP 409 冲突，核对推荐项颜色、输入焦点、目标模式和失败回滚。该项未使用真实账号，也未验证原生安装包。

## 取舍和验收顺序

1. 从已完成联调的 [整合快照](https://github.com/ZASENJC/codabot/commit/bc9f02de65acb132f6d7c24f7dcccf4f936961d1) 引入文档、远控媒体、News 和工作连续性。原生文档引擎以 `plan/codaDocs` 的目录树为核对基准，前端保留整合分支的后续编辑修复。已有内容不再从每条分支重复合并。
2. 按[文档引擎设计](./codaDocsDesign.md)检查 Word、Excel、PDF、PPT 的打开、原件保护、修改、另存、关闭与进程交接。区分独立产品裁剪和完整桌面构建。
3. 按[解耦方案](./codaDecouplingPlan.md)接入双项读取和会话日志。驱动只接收本次需要的文件对象和策略，检查并发结果仍按请求顺序返回、取消与异常后日志可恢复。
4. 保留开发分支的多轨事件、启动设置、ACP 重连及会话一致性修复。复核远控申请与实际显示器能力、断线后草稿、未保存编辑及订阅更新。
5. 检查工作区编译、独立产品、前端类型、模块生产构建、路由清单和顶层依赖。跨平台实机、升级、真实模型和云端流程单列验收，构建成功不代表这些场景已完成。

独立的本地 Claude Code、联调工具设计、旧分叉预览和其他未核定的项目不随本次整合进入开发分支。保留来源分支与各自审查记录。
