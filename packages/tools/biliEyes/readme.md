# B 站冲浪（`@coda/tool-bili-eyes`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"biliEyes"` |
| 包名 | `@coda/tool-bili-eyes` |
| `displayName` | `"B 站冲浪"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `true`（`src/loginPanel.vue`） |
| 构建产物与运行目录 | `build/tools/biliEyes.tool.js` / `data/tools/biliEyes.tool.js` |

## 功能职责

提供 Bilibili 观察与阅读能力，支持扫码或 Cookie 登录管理、首页个性化推荐流、全站综合热门、分区排行榜、WBI 签名视频搜索、视频详情与标签、弹幕解码与高能时刻热力分析、CC/AI 字幕文稿提取、评论区读取、UP 主投稿列表查询，以及下载视频封面与截取关键帧画面到当前工作区。

## 接口与能力

1. **Agent 工具 `biliEyes`（`action` 分发）**：

| `action` | 说明 | 主要参数 |
| --- | --- | --- |
| `status` | 实时查询登录状态与账号 UID/昵称，不返回 Cookie | 无 |
| `feed` | 获取首页推荐视频流；有 Cookie 时拉取个性化推荐，未配置或失败时回退全站热门 | `count` |
| `popular` | 获取 B 站全站综合热门视频列表 | `page`、`count` |
| `ranking` | 获取全站或指定分区排行榜（`rid=0` 全站，`1` 动画，`3` 音乐，`4` 游戏，`5` 娱乐，`36` 知识，`119` 鬼畜，`129` 舞蹈，`160` 生活，`181` 影视，`188` 科技） | `rid`、`count` |
| `search` | 基于 WBI 签名搜索视频并清理标题 HTML 标签 | `keyword`、`order`（`totalrank`/`click`/`pubdate`/`dm`/`stow`）、`page`、`count` |
| `videoDetail` | 获取视频详情（标题、简介、UP 主、播放/弹幕/点赞/投币/收藏、分 P `cid`、标签与热评） | `bvid`（或视频链接）或 `aid`、`pageNumber` |
| `danmaku` | 解压弹幕 XML（raw deflate / gzip / UTF-8），统计 15 秒窗口高能时刻与高频弹幕并采样 | `bvid` / `aid`、`cid`、`pageNumber`、`count` |
| `subtitle` | 通过 `x/player/wbi/v2`（回退 `x/player/v2`）获取 CC/AI 字幕并格式化为 `[mm:ss] 内容` | `bvid` / `aid`、`cid`、`pageNumber`、`preferredLan` |
| `comments` | 读取置顶评论、热评或最新评论及楼中楼回复 | `bvid` / `aid`、`sort`（`like`/`time`/`reply`）、`page`、`count` |
| `userVideos` | 基于 WBI 签名查询 UP 主空间投稿列表（投稿接口无点赞数时 `like` 为 `null`） | `mid`、`order`、`keyword`、`page`、`count` |
| `watchFrames` | 下载封面并通过 `context.ffmpeg` 截取视频流关键帧保存到 `.biliEyes/frames/<bvid>/` | `bvid` / `aid`、`cid`、`pageNumber`、`timestampsSec`（最多 8 个）、`frameCount`（`1`–`8`，默认 `4`） |

2. **配置组件与 `manage` 动作（`src/loginPanel.vue`）**：支持扫码登录、刷新二维码、取消扫码、检查账号状态与退出本机登录。扫码 Cookie 保存在 `data/toolData/biliEyes/session.json`（权限 `0600`），优先于手动 Cookie；退出登录同时清除该文件与手动保存的 `cookie`。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与脱敏说明 |
| --- | --- | --- | --- | --- |
| `cookie` | `input` (`password`) | `Bilibili Cookie` | `""` | 最长 `8192` 字符；`props.type === "password"` 且键名为 `cookie`，对外输出由 `redactSecrets` 自动脱敏为 `"[REDACTED]"` |
| `userAgent` | `input` | `自定义 User-Agent` | `""` | 最长 `1024` 字符，留空使用默认桌面端 Chrome UA |
| `defaultCount` | `inputNumber` | `默认返回条数` | `10` | 整数 `1`–`30`，步长 `1` |
| `maxDanmaku` | `inputNumber` | `弹幕采样上限` | `120` | 整数 `20`–`500`，步长 `10` |

## 运行环境与边界

- 仅在桌面后端运行，使用 HTTPS 域名白名单、禁止重定向、单次请求 30 秒超时；Windows 使用独立标准 HTTPS 请求。
- `watchFrames` 通过 `context.files` 与 `context.ffmpeg(signal)` 写入工作区 `.biliEyes/frames/<bvid>/`，视频流最多读取前 `10 MiB`，封面最多 `5 MiB` 并经宿主图片格式检测。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/biliEyes typecheck
bun run --cwd packages/tools/biliEyes build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/biliEyes.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
