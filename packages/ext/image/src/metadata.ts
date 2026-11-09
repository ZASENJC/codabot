import type { ExtDefinition } from "@coda/ext-scaffold/runtime";

export default {
  id: "ext-image",
  displayName: "图片",
  description: "支持 JPG、JPEG、PNG、WebP、GIF、BMP、SVG、AVIF 与 ICO 图片预览及窗口自适应缩放。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  environments: ["desktop", "web"],
  icon: "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#41b883" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="8" cy="8" r="1.5"/><path d="m21 15-5-5L5 21"/></svg>'),
  configRules: [{ type: "switch", field: "fitToWindow", title: "图片适应窗口", value: true }],
  extensions: ["jpg", "jpeg", "png", "webp", "gif", "bmp", "svg", "avif", "ico"],
  resourceKind: "file",
} satisfies Omit<ExtDefinition, "load">;
