-- 渠道目录里的逐模型端点声明（supportedProtocols / supportedEndpoints），供权益展示、预扣与网关派发按条目所属分组校验端点（设计文档 §8.4、§7.5）。
-- codaGateway 不得读取 channelCatalogs.catalog 整列（m025），视图只暴露这两个声明字段，以视图所有者权限读取。
CREATE OR REPLACE VIEW "channelModelEndpoints" AS
SELECT cc."channelId",
       m.key AS "modelId",
       m.value->'supportedProtocols' AS "supportedProtocols",
       m.value->'supportedEndpoints' AS "supportedEndpoints"
FROM "channelCatalogs" cc
CROSS JOIN LATERAL jsonb_each(
  CASE WHEN jsonb_typeof(cc."catalog"->'modelMetadata') = 'object' THEN cc."catalog"->'modelMetadata' ELSE '{}'::jsonb END
) AS m
WHERE jsonb_typeof(m.value) = 'object';

GRANT SELECT ON "channelModelEndpoints" TO "codaGateway";
