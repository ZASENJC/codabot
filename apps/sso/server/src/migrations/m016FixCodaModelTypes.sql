-- ACT: 修正历史渠道自动同步时因旧正则不全被误判为 text 的按次计费媒体与音乐模型分类；
-- 按倍率计费（tokens）的非文本模型不猜测按次价格，仅停用待管理员确认单价后启用。
UPDATE "modelPrices"
SET "mediaType" = 'video',
    "specs" = '{}'::jsonb,
    "updatedAt" = now()
WHERE "mediaType" = 'text'
  AND "billingMode" = 'perCall'
  AND lower("modelId") ~ '(seedance|hailuo|minimax-h3|video|sora|kling|veo|wan|runway|pika)';

UPDATE "modelPrices"
SET "mediaType" = 'image',
    "specs" = '{}'::jsonb,
    "updatedAt" = now()
WHERE "mediaType" = 'text'
  AND "billingMode" = 'perCall'
  AND lower("modelId") ~ '(image|imagine|banana|dall|dall-e|flux|ideogram|recraft|midjourney|seedream|imagen|stable-diffusion)';

UPDATE "modelPrices"
SET "mediaType" = 'music',
    "specs" = '{}'::jsonb,
    "updatedAt" = now()
WHERE "mediaType" = 'text'
  AND "billingMode" = 'perCall'
  AND (lower("modelId") LIKE 'music-%' OR lower("modelId") ~ '(suno|chirp|lyria)');

UPDATE "modelPrices"
SET "mediaType" = 'audio',
    "specs" = '{}'::jsonb,
    "updatedAt" = now()
WHERE "mediaType" = 'text'
  AND "billingMode" = 'perCall'
  AND lower("modelId") !~ '(^music-|suno|chirp|lyria|seedance|hailuo|minimax-h3|video|sora|kling|veo|wan|runway|pika|image|imagine|banana|dall|dall-e|flux|ideogram|recraft|midjourney|seedream|imagen|stable-diffusion)'
  AND lower("modelId") ~ '(seed-audio|seedaudio|tts|speech|audio|whisper|voice)';

UPDATE "modelPrices"
SET "enabled" = false,
    "updatedAt" = now()
WHERE "mediaType" = 'text'
  AND "billingMode" = 'tokens'
  AND (
    lower("modelId") LIKE 'music-%'
    OR lower("modelId") ~ '(suno|chirp|lyria|seedance|hailuo|minimax-h3|video|sora|kling|veo|wan|runway|pika|image|imagine|banana|dall|dall-e|flux|ideogram|recraft|midjourney|seedream|imagen|stable-diffusion|seed-audio|seedaudio|tts|speech|audio|whisper|voice)'
  );
