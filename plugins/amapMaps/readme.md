# 高德地图 MCP 独立接入插件

## 用途

此目录提供高德地图官方 MCP Server 的独立接入配置。插件不实现地图数据代理，也不保存高德 Key。运行时直接连接高德官方 Streamable HTTP MCP 入口。

首批启用的 Bot 使用范围为以下 8 项能力：

1. 地理编码
2. 逆地理编码
3. 关键词搜索
4. 周边搜索
5. 地点详情查询
6. 驾车路径规划
7. 公交路径规划
8. 天气查询

高德官方 MCP 还会声明骑行路径规划、步行路径规划、距离测量和 IP 定位。当前版本不把它们作为首批使用流程，官方服务本身是否返回完整工具清单由高德服务端决定。

## 接入方式

使用 `mcp.config.example.json` 中的 Streamable HTTP 配置，并在运行 Coda 的环境中提供 `AMAP_MAPS_API_KEY`。不要把真实 Key 写入仓库文件、提示词、提交说明或日志。

```json
{
  "mcpServers": {
    "amap": {
      "url": "https://mcp.amap.com/mcp?key=${AMAP_MAPS_API_KEY}"
    }
  }
}
```

如果接入端只支持 Node.js I/O，可使用高德官方包：

```json
{
  "mcpServers": {
    "amap": {
      "command": "npx",
      "args": ["-y", "@amap/amap-maps-mcp-server"],
      "env": {
        "AMAP_MAPS_API_KEY": "${AMAP_MAPS_API_KEY}"
      }
    }
  }
}
```

高德官方文档要求 Node.js 版本至少为 22.14.0。优先使用 Streamable HTTP，只有客户端不支持 HTTP MCP 时才使用 Node.js I/O。

## Coda 前端呈现

Coda 对高德 MCP 的结果做了视觉化呈现，不要求 Bot 重新组织一大段说明文字。

- 地址解析、逆地理编码、地点详情和关键词/周边搜索显示地点卡片。桌面端优先加载高德 JavaScript API 2.0，支持地图拖拽、缩放和地点标记点击。JS SDK 不可用时回退到高德瓦片底图。
- 地点详情或搜索结果返回 `photos`、`photo`、`images` 等图片字段时，卡片会使用返回的真实图片 URL 生成横向轮播，不从前端猜测或替换图片。
- Bot 不要为卡片再次调用 `downloadImage` 或把图片写入会话附件。卡片直接在线请求高德返回的公开图片 URL。只有用户明确要求导出或保存图片时才执行下载。
- 地点和路线内容都使用统一的横向轨道，鼠标滚轮会转换为横向滚动，触控板和触摸屏沿用原生横向滑动与吸附定位。
- 驾车、公交、步行、骑行和距离结果显示路线卡片。地图支持路线拖拽、缩放和起终点标记，正文保留起终点、出行方式、距离、预计用时和可用的步骤摘要。
- 天气结果显示天气概览和按天预报卡片。
- 原始 MCP 结果仍保留在工具详情中，卡片只读取文本和结构化 JSON，不执行返回内容中的 HTML 或脚本。

### JavaScript API 配置

JavaScript API Key 和安全密钥只从本机运行时读取，不写入插件文件。构建桌面端前设置 `VITE_AMAP_JS_KEY` 与 `VITE_AMAP_SECURITY_CODE`，或者由宿主在页面加载前注入 `window.__CODA_AMAP_JS_KEY__` 与 `window.__CODA_AMAP_SECURITY_CODE__`。未配置时保留瓦片回退，不影响 MCP 查询。

## 使用边界

- 地址存在多个候选地点时，Bot 应先向用户确认城市或候选 POI。
- 公交跨城规划必须提供起点城市和终点城市。
- 路线距离、耗时和路况是查询时结果，不能表述为导航保证。
- IP 定位只适合粗略位置判断，不能替代用户明确授权的设备定位。
- 返回给用户的结果应保留数据来源为高德，并避免输出 Key、完整请求 URL 和无关原始响应字段。

## 官方来源

- https://lbs.amap.com/api/mcp-server/
- https://lbs.amap.com/api/mcp-server/gettingstarted
