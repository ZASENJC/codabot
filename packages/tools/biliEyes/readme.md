# B 站冲浪（`biliEyes`）

为 Coda 提供原生的 Bilibili 冲浪与看片能力，支持首页个性化推荐流、全站综合热门、分区排行榜、WBI 签名视频搜索、视频详情与标签、弹幕解码与高能时刻热力分析、CC/AI 字幕文稿提取、评论区热评读取、UP 主空间投稿查询，以及下载视频封面与截取关键帧画面到当前工作区。

## 支持的操作（`action`）

| `action` | 说明 | 常用参数 |
| --- | --- | --- |
| `status` | 实时查询登录状态与账号 UID/昵称，不返回 Cookie | 无 |
| `feed` | 获取首页推荐视频流；配置 Cookie 时拉取个性化推荐，未配置或失败时自动回退全站热门 | `count` |
| `popular` | 获取 B 站全站综合热门视频列表 | `page`, `count` |
| `ranking` | 获取全站或指定分区排行榜（`rid=0` 全站，`1` 动画，`3` 音乐，`4` 游戏，`36` 知识，`119` 鬼畜，`160` 生活，`181` 影视，`188` 科技） | `rid`, `count` |
| `search` | 基于 WBI 签名搜索 B 站视频，自动清理标题中的高亮 HTML 标签 | `keyword`, `order`, `page`, `count` |
| `videoDetail` | 获取视频详情（标题、简介、UP 主、播放/弹幕/点赞/投币/收藏数据、分 P `cid` 列表、标签与前排热评） | `bvid`（或视频链接）或 `aid`, `pageNumber` |
| `danmaku` | 拉取并解压视频弹幕 XML（支持 raw deflate / gzip / UTF-8），按视频时间轴排序，统计 15 秒窗口高能时刻与高频弹幕梗并均匀采样 | `bvid` / `aid`, `cid`, `pageNumber`, `count` |
| `subtitle` | 通过 `x/player/wbi/v2`（自动回退 `x/player/v2`）获取 CC 或 AI 字幕轨道，下载 JSON 字幕并格式化为 `[mm:ss] 内容` 时间轴文稿 | `bvid` / `aid`, `cid`, `pageNumber`, `preferredLan` |
| `comments` | 读取视频评论区置顶评论、热评或最新评论及楼中楼回复 | `bvid` / `aid`, `sort`（`like`/`time`/`reply`）, `page`, `count` |
| `userVideos` | 基于 WBI 签名查询指定 UP 主（`mid`）的空间投稿视频列表 | `mid`, `order`, `keyword`, `page`, `count` |
| `watchFrames` | 下载视频封面图并通过工作区 `context.ffmpeg` 从视频流截取关键帧保存到 `.biliEyes/frames/<bvid>/`，便于配合视觉读图能力直接“看画面” | `bvid` / `aid`, `cid`, `pageNumber`, `timestampsSec`, `frameCount` |

## 技术特性

- **内置 WBI 签名与缓存**：自动从 `https://api.bilibili.com/x/web-interface/nav` 提取 `img_url` 与 `sub_url`，按 64 位置换表生成 32 位 `mixinKey`（缓存 30 分钟），对请求参数排序、过滤 `!'()*` 特殊字符并计算 MD5 `w_rid` 与 `wts`。
- **弹幕多格式解码与热点分析**：支持 `x/v1/dm/list.so` 与 `comment.bilibili.com/<cid>.xml`，自动识别 raw deflate、gzip 与纯文本 XML，提取全曲高密度弹幕区间（`hotspots`）与高频弹幕短语（`topPhrases`）。合法空 XML 返回零条；风控 HTML、错误 JSON 或下载失败会报错，不伪装成无弹幕。
- **字幕错误处理**：WBI 播放器失败时尝试普通播放器接口；两者失败会报错，只有成功返回但没有字幕轨道时才提示无字幕。下载的字幕 JSON 必须包含合法的时间与文本数组，错误 JSON 不算空字幕。取消请求不会触发后续回退。
- **工作区安全文件与 FFmpeg 截帧**：通过 `context.files` 与 `context.ffmpeg(signal)` 将封面图和视频关键帧写入 `.biliEyes/frames/<bvid>/`，每次调用独立命名并清理临时视频。视频最多读取前 10 MiB，封面最多 5 MiB，响应头及流式读取均检查大小，服务端忽略 Range 时也不会无限下载；封面还须通过宿主图片格式检测。
- **投稿字段**：投稿接口的 `length` 映射到 `duration`（如 `04:27`）；视频卡片接口未提供点赞数时，`like` 返回 `null`，不伪装为零。需要点赞数时可查询 `videoDetail`。
- **截帧时间与回退边界**：`timestampsSec` 中的时间点逐个截取，不改成其他时间；同时提供 `frameCount` 时不能小于时间点数量。时间必须小于所选分 P 时长，`cid` 与 `pageNumber` 必须一致。不指定时间时在前 45 秒或更短的视频时长内采样。视频片段缺少索引或不包含目标画面时可能无法截帧；失败会列出对应时间点与实际错误（每条最多 1000 字符），不再统一归因于片段大小。全部失败且封面已成功保存时才返回封面回退，封面和帧均不可用则报错。封面不代表指定时间的画面。

## 插件配置

配置页支持扫码登录、刷新二维码、取消扫码、检查账号状态和退出本机登录。使用哔哩哔哩 App 扫码并在手机确认后，服务端还会调用 nav 验证账号在线，成功才保存。二维码请求在内存中保留三分钟；保存或关闭面板会先停止轮询、等待当前在途请求结束后再取消未完成的二维码请求。首次状态检查失败或已填写手动 Cookie 时仍可直接退出本机登录。网络失败会停止轮询，可手动检查状态或刷新二维码。

扫码 Cookie 只保存在插件专属数据目录 `toolData/biliEyes/session.json`，通过 `@coda/file` 原子写入（0600），不进入配置接口、聊天结果或浏览器存储。它是本机凭据文件，未做额外加密，应随应用数据目录保护；Windows 访问控制仍取决于目录 ACL。已扫码账号优先于旧手动 Cookie；退出本机登录同时清除该文件与已保存的手动 Cookie，不撤销其他设备的会话。登录失效后需重新扫码，本版不实现自动刷新。

请求使用 HTTPS 域名白名单、禁止重定向、30 秒时限；Windows 使用独立的标准 HTTPS 请求，其他平台关闭 fetch 连接复用，不自动重试请求。修复了弹幕 `count` 小于 10 时仍返回 10 条的问题。登录不能保证绕过 B 站风控；游客无字幕轨道与网络失败仍分别报告。

在“设置 → 插件管理 → 已安装”中找到“B 站冲浪”，可配置：

- **Bilibili Cookie**（`cookie`）：可选，填写浏览器 B 站 Cookie（包含 `SESSDATA=...` 或直接填写 `SESSDATA` 值），用于解锁个性化首页推荐流、AI 字幕接口与更高画质视频流；留空则以游客模式运行。
- **自定义 User-Agent**（`userAgent`）：可选，留空使用默认桌面端 Chrome UA。
- **默认返回条数**（`defaultCount`）：推荐、热门、排行、搜索、评论与投稿列表默认条数（默认 `10`）。
- **弹幕采样上限**（`maxDanmaku`）：单次解析弹幕时返回的代表性采样条数上限（默认 `120`）。
