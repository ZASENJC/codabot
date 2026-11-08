import { mkdir, readFile, writeFile } from "@coda/file";
import { createHash } from "node:crypto";
import { dirname, resolve } from "node:path";

const assetRoot = process.argv[2];
if (!assetRoot) throw new Error("请提供大肥鱼素材库目录");
const projectRoot = resolve(import.meta.dir, "../../..");
const agentRoot = dirname(Bun.resolveSync("@earendil-works/pi-coding-agent", resolve(projectRoot, "apps/desktop/server")));
const photon = await import(Bun.resolveSync("@silvia-odwyer/photon-node", agentRoot));
const sourcePath = "reference/gengjing-gengjing-064-2b9efce369.webp";
const source = await readFile(resolve(assetRoot, sourcePath));
const image = photon.PhotonImage.new_from_byteslice(new Uint8Array(source));
const pixels: Uint8Array = image.get_raw_pixels();
const sourceWidth: number = image.get_width();
const outputDir = resolve(assetRoot, "prepared/codaPet");
await mkdir(outputDir, { recursive: true });
const sprites: Record<string, string> = {};
const frames = [
  { name: "front", x: 80, y: 70, width: 440, height: 640 },
  { name: "side", x: 550, y: 70, width: 380, height: 640 },
  { name: "back", x: 950, y: 70, width: 400, height: 640 },
];
const previewWidth = 660;
const previewHeight = 640;
const preview = new Uint8Array(previewWidth * previewHeight * 4);
for (let y = 0; y < previewHeight; y++) {
  const color = y < 320 ? [246, 247, 251] : [28, 33, 45];
  for (let x = 0; x < previewWidth; x++) preview.set([...color, 255], (y * previewWidth + x) * 4);
}
for (const [frameIndex, frame] of frames.entries()) {
  const { width, height } = frame;
  const rgba = new Uint8Array(width * height * 4);
  for (let y = 0; y < height; y++) {
    const start = ((frame.y + y) * sourceWidth + frame.x) * 4;
    rgba.set(pixels.subarray(start, start + width * 4), y * width * 4);
  }
  const background = new Uint8Array(width * height);
  const queue = new Int32Array(width * height);
  let count = 0;
  function visit(index: number) {
    if (background[index]) return;
    const offset = index * 4;
    const channels = [rgba[offset]!, rgba[offset + 1]!, rgba[offset + 2]!];
    if (Math.max(...channels) - Math.min(...channels) > 20 || channels.some(value => Math.abs(value - 213) > 25)) return;
    background[index] = 1;
    queue[count++] = index;
  }
  for (let x = 0; x < width; x++) { visit(x); visit((height - 1) * width + x); }
  for (let y = 0; y < height; y++) { visit(y * width); visit(y * width + width - 1); }
  for (let head = 0; head < count; head++) {
    const index = queue[head]!;
    const x = index % width;
    const y = Math.floor(index / width);
    if (x > 0) visit(index - 1);
    if (x + 1 < width) visit(index + 1);
    if (y > 0) visit(index - width);
    if (y + 1 < height) visit(index + width);
  }
  let minX = width, minY = height, maxX = 0, maxY = 0;
  for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
    const index = y * width + x;
    const offset = index * 4;
    if (background[index]) { rgba.fill(0, offset, offset + 4); continue; }
    const edge = (x > 0 && background[index - 1]) || (x + 1 < width && background[index + 1])
      || (y > 0 && background[index - width]) || (y + 1 < height && background[index + width]);
    if (edge) {
      const distance = Math.max(...[0, 1, 2].map(channel => Math.abs(rgba[offset + channel]! - 213)));
      const alpha = Math.min(1, distance / 70);
      rgba[offset + 3] = Math.round(alpha * 255);
      for (let channel = 0; channel < 3; channel++) {
        rgba[offset + channel] = Math.max(0, Math.min(255, (rgba[offset + channel]! - 213 * (1 - alpha)) / alpha));
      }
    }
    minX = Math.min(minX, x); maxX = Math.max(maxX, x);
    minY = Math.min(minY, y); maxY = Math.max(maxY, y);
  }
  const canvas = new Uint8Array(440 * 640 * 4);
  const startX = Math.floor((440 - (maxX - minX + 1)) / 2);
  const startY = 620 - (maxY - minY + 1);
  for (let y = minY; y <= maxY; y++) for (let x = minX; x <= maxX; x++) {
    canvas.set(rgba.subarray((y * width + x) * 4, (y * width + x) * 4 + 4), ((startY + y - minY) * 440 + startX + x - minX) * 4);
  }
  const sprite = new photon.PhotonImage(canvas, 440, 640);
  const bytes = sprite.get_bytes();
  await writeFile(resolve(outputDir, `${frame.name}.png`), bytes);
  sprites[frame.name] = Buffer.from(bytes).toString("base64");
  const small = photon.resize(sprite, 220, 320, photon.SamplingFilter.Lanczos3);
  const smallPixels: Uint8Array = small.get_raw_pixels();
  for (let row = 0; row < 2; row++) for (let y = 0; y < 320; y++) for (let x = 0; x < 220; x++) {
    const input = (y * 220 + x) * 4;
    const output = ((row * 320 + y) * previewWidth + frameIndex * 220 + x) * 4;
    const alpha = smallPixels[input + 3]! / 255;
    for (let channel = 0; channel < 3; channel++) preview[output + channel] = Math.round(smallPixels[input + channel]! * alpha + preview[output + channel]! * (1 - alpha));
  }
  small.free(); sprite.free();
  console.log(`${frame.name}: ${maxX - minX + 1}×${maxY - minY + 1}, PNG ${bytes.length} bytes`);
}
image.free();
const contact = new photon.PhotonImage(preview, previewWidth, previewHeight);
await writeFile(resolve(outputDir, "preview.png"), contact.get_bytes());
contact.free();
const attribution = {
  sourcePath,
  sourceSha256: createHash("sha256").update(source).digest("hex"),
  sourceUrl: "https://img.aigengtu.com/meme/064.webp",
  sourcePage: "https://aigengtu.com/",
  credit: "原图署名：知乎 @阿蓉；鲸鱼娘社区二创",
  license: "社区二创，权利归原作者；非商业粉丝向使用，商用需另行确认授权。图片不适用项目代码的 MIT 许可。",
  processing: "三视图裁切；外部连通灰背景去除；边缘去灰；透明画布 440×640，脚底统一到 y=620。",
};
await writeFile(resolve(outputDir, "manifest.json"), JSON.stringify({ ...attribution, frames }, null, 2));
await writeFile(resolve(import.meta.dir, "src/petSprites.json"), JSON.stringify({ attribution, width: 440, height: 640, sprites }));
