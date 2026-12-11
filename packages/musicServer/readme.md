# 跨端音乐与目录服务（`@coda/music-server`）

`@coda/music-server` 提供服务端共用的 SSO 模型目录解析、音乐模型能力投影、音乐伙伴接口占位（Rust 新后端下暂未开放）、歌词词典资源定位，以及网易云歌词检索和 B 站视频音频提取能力。

## 公开入口

| 入口 | 源码文件 | 职责 |
| --- | --- | --- |
| `@coda/music-server/config` | `./src/config.ts` | `getPublicMusicConfig()`，读取 `CODA_SIFENG_ENABLED` 与 `CODA_NETEASE_API_BASE` 生成公开音乐功能开关 |
| `@coda/music-server/lyricsAssets` | `./src/lyricsAssets.ts` | `lyricsAssetPath(asset)`，校验并定位日文歌词词典文件（支持 `CODA_LYRICS_ROOT` 覆盖） |
| `@coda/music-server/catalog` | `./src/catalog.ts` | `createMusicCatalog(partner)`，结合 `@coda/music` 模型配置与伙伴目录投影可用音乐模型、档位与功能开关（另读 `CODA_BILIBILI_ENABLED`） |
| `@coda/music-server/netease` | `./src/netease.ts` | `neteaseConfig()`、`searchNeteaseLyrics()`、`prepareNeteaseLyrics()`、`neteaseHttpError()`，按 `issuer + userId` 隔离作用域并清洗 LRC 时间戳与演职员行 |
| `@coda/music-server/modelCatalog` | `./src/modelCatalog.ts` | `createCloudModelCatalog(env)`、`parseLegacyUuidModelId`、`resolveOnlineModelId`、`dedupAndSortGatewayModels`：核验 `CODA_SSO_ORIGIN` 签发方并校验 `modelSpec`，去重排序 `isPrimary` 主条目、内存回退旧 `<模型>@<UUID>` 并按分类顺序输出模型列表 |
| `@coda/music-server/identity` | `./src/identity.ts` | `MusicIdentity` 接口定义，声明宿主需注入的 `ssoOrigin`、安全出站 `fetchRequest`、租户判定、会话实时核验与权益读取方法 |
| `@coda/music-server/bilibili` | `./src/bilibili.ts` | `resolveBilibiliVideo()`、`readBilibiliAudio()`，配合 `./src/outbound.ts`（域名白名单、DNS 解析校验与私网/Loopback SSRF 阻断）和 `./src/bilibiliMp4.ts`（分片 AAC 重封装为 M4A）提取公开视频音频 |
| `@coda/music-server/partner` | `./src/partner.ts` | `createMusicPartner(identity)`，Rust 新后端不迁移 `/api/sso/music/*`：`configured` / `status` 恒报未配置，`start`、`request`、`publicRequest` 一律返回 503「暂未开放」，`disconnect` 类方法为空操作 |
| `@coda/music-server/runtime` | `./src/runtime.ts` | `createMusicRuntime(identity, modelCatalog, musicCatalog)`，按当前会话权益汇总普通媒体模型、音乐模型与公开配置 |

## 职责与边界

- **内部依赖**：`@coda/identity`、`@coda/media`、`@coda/music`、`@coda/providers`（以及第三方库 `zod`）。
- **使用方**：`apps/lite/server`（`src/utils/cloud/*`、`src/utils/music/*`）。
- **明确不做**：
  - 不直接注册 Express 路由、不读写业务数据库或 S3 对象存储，也不保存上游站点密钥。
  - 音乐伙伴连接、来源上传、作品列表与历史伙伴任务查询在 Rust 新后端下均不可用（`partner` 统一返回 503）；新音乐生成待网关二期开放线上媒体接口。
  - 模型目录只消费 SSO 返回并经 schema 校验的 `modelSpec`，不在客户端或线上 Web 后端自行推断上游站点模型配置。

## 常用命令

```sh
bun run --cwd packages/musicServer typecheck
```

## 相关文档

- [AGENTS.md · 模块边界](../../AGENTS.md#模块边界)
- [AGENTS.md · 工程清单与工程位置](../../AGENTS.md#工程清单与工程位置详见-docscrossdevicehandoffmd)
- [双端模块边界（`docs/moduleBoundaries.md`）](../../docs/moduleBoundaries.md)
