export function getPublicMusicConfig() {
  const sifeng = process.env.CODA_SIFENG_ENABLED === "1";
  return {
    sifeng,
    neteaseLyrics: sifeng && Boolean(process.env.CODA_NETEASE_API_BASE?.trim()),
    bilibiliAudio: false,
    sourceUpload: false,
    workSources: false,
  } as const;
}
