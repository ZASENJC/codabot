# Web 媒体画布

[设计](../../docs/webCanvasDesign.md) · [账号与网关](../../docs/rules/identity.md) · [媒体兼容层](../../docs/mediaCompatibilityLayer.md)

[页面](src/app.vue)和[同源服务](server/index.ts)独立构建为一个镜像。[首页](src/boardHome.vue)列出当前身份的全部画布，与桌面 Work 首页共用[瀑布流和幻灯片](../../packages/canvas/src/galleryView.vue)，可新建、重命名和删除。还没有画布时直接进入一张空白画布。打开的画布记在地址里，刷新后回到原处，浏览器后退回到列表。[Web 入口](src/canvasBoard.vue)通过[共享画布](../../packages/canvas/readme.md)编辑文本、参考图、图片、音乐和视频节点。双击或右击空白处、使用底栏都能添加节点，把文本或参考素材连到生成节点。[节点卡片](src/boardNode.vue)和桌面 Work 共用外观与操作。单选图片、音乐、视频节点展开参数面板，双击标题改名，右键菜单可设置颜色、创建副本或移除节点。拖动卡片边角调整尺寸。文本节点通过“编辑”修改正文。浏览器按需加载[生成表单](src/generationForm.vue)和整理算法。生成表单和桌面节点共用音乐编辑器、视频设置和素材预览。视频节点按账号目录和共享模型预设提供文生、首尾帧和多模态参考，可选模型支持的画幅（含自适应）、时长和分辨率。图片节点可选模型支持的分辨率与比例，连接参考图或已生成的图片时按图生图提交。音乐节点在支持上传的灵感模式接受参考音频。选中卡片后通过上方工具栏切换、下载或预览输出，可以把当前输出连到后续节点。输入引用支持拖动和 Alt + 左右方向键排序。双击连线断开。左下工具栏可显示小地图、切换吸附和连线，窄屏下由工具按钮展开。按住 Shift 框选，使用撤销、重做、适应视图和整理画布操作结构。生成结果可试听、预览与下载。[浏览器媒体适配器](src/canvasHost.ts)按当前账号获取模型、提交任务并续查结果。

[浏览器存储](src/board.ts)在当前 Origin 的 IndexedDB 按身份分区，保存每张画布的名称、内容、素材和视口。旧版每个身份只有一张画布，首次打开新版页面时自动转成列表里的一张。转换后旧版页面打不开这份数据，回滚镜像会让已升级的浏览器无法使用。访客画布独立，登录时可以选择复制到账号，访客原件保留。同一张画布的并发写入校验修订号。清除站点数据会删除本机内容。

## 在本地 Coda 中打开

登录后，画布顶栏的「在本地 Coda 中打开」经 `coda://canvas` 唤起 Coda Bot。桌面确认来源网站和保存位置后，网页才开始传输，完成后桌面存成新工程并进入 Work 画布。

- [打包](src/projectPackage.ts)把画布换成桌面工作台 JSON 和 `assets/` 素材。文本、参考素材、生成参数、全部生成结果、连线、编号、配色和位置都会带过去，进行中的任务留在网页。连到音乐节点的文本并入音乐草稿，与网页提交时一致。单张画布的素材合计至多 500 MB。桌面只认约定的字段，增减时见[设计](../../docs/webCanvasDesign.md#在本地-coda-中打开)。
- [交接服务](server/handoff.ts)凭一次性票据把网页上传的分块转给桌面的下载响应，每块 4 MiB，不落盘也不留存。票据绑定登录会话，等待桌面确认至多 10 分钟，同一会话只保留最近一次。任一端中断时另一端立即收到失败。
- 桌面只从公网 HTTPS 地址下载，本机调试地址和内网部署不能交接。反向代理的请求体上限须不小于 26 MiB（与生成接口相同）。
- 每次打开都存成一份新工程，之后两端各自编辑，不互相同步。手机和平板不显示这个入口。

## 构建和配置

在仓库根目录运行 `bun install --frozen-lockfile`。`bun run --cwd apps/web typecheck` 检查类型，`bun run --cwd apps/web build` 通过 Vite 同步构建页面和同源服务，生成 `build/webCanvas/ui` 和 `build/webCanvas/server`。配置环境后用 `bun run --cwd apps/web start` 启动。改动 [API 文件](server/routes)后用 `bun run --cwd apps/web routes` 更新[路由表](server/router.ts)。

容器构建上下文为仓库根目录。镜像只包含运行时与 Web 构建产物，进程使用普通用户，监听容器的 3000 端口。

```sh
docker build -f apps/web/dockerfile -t coda-web .
docker run --rm --env-file "$webEnv" -p "$webPort:3000" coda-web
```

`webEnv` 指向运行环境文件，`webPort` 为宿主发布端口。镜像默认使用生产模式。反向代理保留页面原始 Host，浏览器通过 HTTPS 访问。

| 环境变量 | 含义 |
| --- | --- |
| `CODA_CLOUD_ORIGIN` | 浏览器可见的独立 Web 根地址。回调为该地址下的 `/api/cloud/auth/callback` |
| `CODA_SSO_ORIGIN` | Coda SSO 根地址，签发方为该地址下的 `/oidc` |
| `CODA_GATEWAY_ORIGIN` | 模型网关根地址，与 SSO 公布的地址一致 |
| `CODA_WORKBENCH_CLIENT_SECRET` | 已启用并登记上述精确回调的 `codaWorkbench` 机密客户端凭据，仅启动时注入 |

本机调试显式设 `NODE_ENV=development` 时可用 HTTP 回环地址。浏览器与容器都要能按配置地址访问 SSO，Web 的回调地址登记在 SSO。登录只有 Coda 账号一个入口。SSO 的 `GET /api/meta` 声明 `modelSources` 时，登录会一并申请 `coda.sources`，所以要先升级允许 `codaWorkbench` 使用它的 SSO，再发布这一版。模型与操作由网关按当前账号及其关联的站点账号提供。

## 运行边界

[模型目录](server/catalog.ts)优先显示网关提供的有效名称，缺省时使用预设名称或上游模型 ID。关联站点账号的模型标明站点与账号，没选过模型时不自动选它们。[付款账号](server/sources.ts)从模型编号认出，任务的提交、续查、音源和下载授权都用同一个，令牌只留在服务端。关联失效时报错，不换成别的账号。视频提交按账号目录选择端点，按请求编号恢复时使用原任务回执里的端点。两者共用[视频适配器](../../packages/providers/src/compat/videoAdapters.ts)。

[登录](server/auth.ts)使用授权码和 PKCE。单实例在进程内保存短期登录流程、会话、令牌与任务句柄。重启后需要重新登录。页面只接收 HttpOnly 会话 Cookie。[生成服务](server/media.ts)经账号网关提交图片、音乐创作和视频任务。状态未确认时查询原请求。仅在同源服务没有这个任务、网关也明确答复没有提交过时，可手动沿用原请求编号，重传提交时保存的素材与参数，其他答复见[按请求编号续查](../../docs/mediaCompatibilityLayer.md#按请求编号续查)。参考素材以二进制表单发送。支持 PNG、JPEG、WebP 图片（用于图片生成时单张至多 20 MiB，用于视频时至多 8 MiB）、MP3、M4A、AAC、WAV、FLAC、OGG、Opus 音频（单段至多 20 MiB）和 MP4、MOV、WebM 视频。单次合计至多 25 MiB，实际数量与组合还受模型声明限制。参考音频经网关的 `/v1/music/sources` 上传，网关启用音源存储时才可用。音乐和视频单个返回文件上限 100 MiB。图片随响应直接返回，网关不保存，单次至多约 48 MiB。内容放在同源服务的内存里等网页取走，保留 15 分钟。单个会话至多占用 128 MiB，全站至多 512 MiB，生成中的任务按 16 MiB 预占。超出时先释放已被取走的图片，仍不够就暂不接受新的图片任务。没取回的图片找不回来，页面会提示核对用量后重新生成。画布与已取回的产物只存浏览器本地。
