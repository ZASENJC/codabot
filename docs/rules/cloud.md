# 云端存储与服务端

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

## 对象存储

- **用途**：线上 Web 没有工作台与浏览器本地文件夹，也不提供素材直传。R2 只承载线上 Coda Cloud 的生成结果（MVP 阶段线上媒体生成暂未开放）（`kind:"generated"`，页面经 `/api/cloud/assets/read` 预览或下载）以及保留的内部音乐提取写入（`bilibiliSources.ts`）。`input`/`generated` 素材创建 24 小时后由定时清理删除（工程仍有排队或运行中任务时顺延）。
- **单入口**：素材字节在 `apps/lite/server` 中只经 `src/utils/cloud/objectStorage.ts` 的 `createCloudObjects()` 读写，其他代码与前端不得直接接触 S3，S3 操作也不放进 `file` 子包。
- **对象与权限**：对象键固定为 `users/<userId>/projects/<projectId>/assets/<assetId>`，原始文件名只存为数据库元数据。Bucket 私有，不设对象 ACL，任何请求都不带 `acl` 参数或 `X-Amz-Acl` 头。AWS 需允许限定在 `users/` 前缀内的 `s3:ListBucket`，否则读不存在的键会得到 403；403 不能当作“对象不存在”。
- **写入限制**：内部写入限定大小与可识别媒体类型（同时限制单用户与进程内并发）；不新增浏览器或桌面直传 S3 的接口，也不为此放宽 Bucket 策略或 CORS。
- **预览与下载**：预览只返回有效期 600 秒、绑定单个对象的签名地址，返回前核对对象存在且大小与记录一致：对象缺失或大小不符返回 409；存储故障（403、5xx 等）返回 503 并保留 cause，不透传 S3 的错误 XML。下载由服务端转发，保留原文件名、`Content-Length`、`Content-Disposition` 和 Range 行为。
- **旧本地素材迁移**：只有本地大小等于记录、且远端大小明确不等于记录时才允许覆盖；远端大小无法确定时按存储故障阻止启动，不当作 0。其他冲突一律阻止启动，并保留两端文件。
- cloud 模式缺少 `CODA_S3_*` 配置时直接启动失败，不回退到服务器本地目录。

## 线上工作台与云端 Bun 服务端（`apps/lite/server` 等）

- 云端服务端技术栈为 Bun、TypeScript、ESM、Express。
- **一个接口一个文件**：`apps/lite/server/src/routes/**/*.ts` 中每个文件只注册一个方法与路径（文件内写 `"/"`），路径由文件相对路径生成并加上 `/api` 前缀，`index.ts` 对应所在目录本身；HTTP 方法由注册语句决定。`routes/` 下不放非路由文件。中间件与响应格式复用 `@coda/server-kit`，不搭 controller/service 分层。
- 增删、移动接口文件后执行 `bun run --cwd apps/lite/server routes`，不手改 `src/router.ts`。改动路径或方法前，先搜索并同步所有调用方。
- 跨包只经包名和其声明的 exports 引用，不穿透到 `src/`；Node 内置模块用 `node:` 前缀，纯类型引用用 `import type`。代码使用双引号、分号、两空格缩进。
- 外部输入用 `validateFields` + Zod 校验（默认校验 body，query 和 params 需显式指定）。响应使用 `success` / `error` 包装成 `{ code, data, message }`，HTTP 状态码另用 `res.status()` 设置；普通异常交给统一错误处理，不吞掉写入失败。
