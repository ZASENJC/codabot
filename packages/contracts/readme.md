# 共享契约

`@coda/contracts` 提供前后端共用的类型、工程清单解析和相关数据处理工具。

## 公开入口

| 入口 | 源码 | 职责 |
| --- | --- | --- |
| `@coda/contracts/agent/types` | [src/agent/types.ts](./src/agent/types.ts) | Agent 事件、引用、上下文和子 Agent 类型 |
| `@coda/contracts/agent/mentionSources` | [src/agent/mentionSources.ts](./src/agent/mentionSources.ts) | 画布与素材引用的数据类型、查询和构造 |
| `@coda/contracts/singleAgent/types` | [src/singleAgent/types.ts](./src/singleAgent/types.ts) | 单 Agent 工具、结果、状态和事件类型 |
| `@coda/contracts/desktop` | [src/desktop.ts](./src/desktop.ts) | 桌面运行时、协议请求和更新信息类型 |
| `@coda/contracts/projectManifest` | [src/projectManifest.ts](./src/projectManifest.ts) | 工程清单类型、严格解析和素材路径生成 |
| `@coda/contracts/nodeMenu` | [src/nodeMenu.ts](./src/nodeMenu.ts) | 节点菜单的归一化、解析、过滤和序列化 |
| `@coda/contracts/modelReasoning` | [src/modelReasoning.ts](./src/modelReasoning.ts) | 模型思考等级与类型 |
| `@coda/contracts/customModel` | [src/customModel.ts](./src/customModel.ts) | 自定义供应商模型标识的生成、解析与展示 |
| `@coda/contracts/documentFormats` | [src/documentFormats.ts](./src/documentFormats.ts) | 文档和文本格式、MIME 类型识别与文本解码 |

## 职责与边界

- 依赖 `@coda/identity` 和 `@coda/tools-scaffold` 的类型。
- [桌面服务](../../apps/desktop/server)、[桌面外壳](../../apps/desktop/shell)、[桌面前端](../../apps/desktop/web)和 [`@coda/model-icons`](../modelIcons) 使用这些公开子路径。
- 工程清单入口只定义结构、解析和路径规则；清单文件的读写由宿主负责。清单中的站点和用户标识只用于提示，不是授权依据。
- 本包不提供 Agent 运行时或桌面宿主的具体实现；宿主按契约装配相应能力。

## 常用命令

在本包目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run typecheck` | 执行本包 TypeScript 类型检查。 |

## 相关规范

- [仓库模块边界](../../AGENTS.md#模块边界)
- [跨端接力：工程清单与素材路径](../../docs/crossDeviceHandoff.md#2-严格工程清单与素材路径)
