UPDATE "modelPrices"
SET "pricingSyncStatus" = 'missing',
    "pricingSyncReason" = '等待按分类主计费分组重新同步上游价格',
    "updatedAt" = now()
WHERE "pricingSyncStatus" IN ('synced', 'stale');
