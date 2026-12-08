export type LightingSettings = {
  azimuth: number;
  elevation: number;
  brightness: number;
  lightColor: string;
  rimLight: boolean;
  rimAzimuth: number;
  rimElevation: number;
  rimBrightness: number;
  rimColor: string;
  preset: string;
  smartDesc: string;
};

export type MultiAngleSettings = {
  azimuth: number;
  elevation: number;
  distance: number;
  lens: "standard" | "wide";
};

export type AspectOption = {
  id: string;
  label: string;
  ratio: number | null;
  iconW: number;
  iconH: number;
};

// 对齐 packages/nodes/imageNode/src/imageInpaint.ts 的既有局部重绘指令协议
export const inpaintInstruction =
  "对父节点提供的第一张原图片进行局部重绘。第二张图片是同一原图的标注图，红色涂抹标出了需要修改的区域；红色仅用于指示选区，不要把标注画进结果。只修改标注区域，保留原图的构图、尺寸比例和区域外内容，返回完整图片。";

export function buildInpaintPrompt(prompt: string): string {
  const trimmed = prompt.trim();
  return trimmed.startsWith(inpaintInstruction)
    ? trimmed
    : `${inpaintInstruction}\n\n重绘要求：\n${trimmed}`;
}

// 对齐 packages/nodes/imageNode/src/imageLighting.ts 的 8 组真实光影预设
export const lightingPresets = [
  {
    id: "film",
    label: "柔曝胶片",
    accent: "#f5dec0",
    prompt: "airy high-key exposure with gently faded highlights, broad soft illumination and a subtle analogue-film finish",
    settings: { azimuth: 0, elevation: 25, brightness: 85, lightColor: "#fff3dd", rimLight: false },
  },
  {
    id: "blue",
    label: "冰蓝背光",
    accent: "#7eb4ff",
    prompt: "a cool blue backlight separating the silhouette from the scene, restrained frontal fill and a luminous atmospheric edge",
    settings: { azimuth: 0, elevation: 20, brightness: 25, lightColor: "#ffffff", rimLight: true, rimAzimuth: -180, rimElevation: 20, rimBrightness: 70, rimColor: "#72a7ff" },
  },
  {
    id: "portrait",
    label: "经典肖像",
    accent: "#e2d6c8",
    prompt: "a sculpted portrait key light from the upper side, a small triangular highlight on the shadowed cheek and rich painterly tonal depth",
    settings: { azimuth: -45, elevation: 35, brightness: 50, lightColor: "#ffffff", rimLight: false },
  },
  {
    id: "neon",
    label: "霓虹夜色",
    accent: "#5be3ec",
    prompt: "contrasting cyan and pink light spilling across existing surfaces, vivid nocturnal color separation and a futuristic urban mood",
    settings: { azimuth: 90, elevation: 10, brightness: 55, lightColor: "#52e5ec", rimLight: true, rimAzimuth: -135, rimElevation: 15, rimBrightness: 65, rimColor: "#ff67ca" },
  },
  {
    id: "sunset",
    label: "暮色暖调",
    accent: "#ffad69",
    prompt: "low amber sunset illumination, elongated soft shadows and warm nostalgic color with a dreamy dusk atmosphere",
    settings: { azimuth: -120, elevation: 10, brightness: 65, lightColor: "#ffad69", rimLight: true, rimAzimuth: 150, rimElevation: 10, rimBrightness: 50, rimColor: "#ffc078" },
  },
  {
    id: "noir",
    label: "暗影悬疑",
    accent: "#8a9099",
    prompt: "restrained low-key illumination, dense shadow areas and selective highlights for a tense monochromatic cinematic mood",
    settings: { azimuth: -90, elevation: 30, brightness: 15, lightColor: "#ffffff", rimLight: false },
  },
  {
    id: "golden",
    label: "金色柔光",
    accent: "#ffd28a",
    prompt: "gentle late-afternoon golden light, smooth luminous skin highlights and delicate warm reflections with natural shadow detail",
    settings: { azimuth: -45, elevation: 15, brightness: 65, lightColor: "#ffd28a", rimLight: false },
  },
  {
    id: "steel",
    label: "冷灰银幕",
    accent: "#b7c9db",
    prompt: "muted steel-blue and slate-grey cinematic lighting, controlled saturation, crisp tonal separation and subtle cool shadows",
    settings: { azimuth: 45, elevation: 25, brightness: 40, lightColor: "#b7c9db", rimLight: false },
  },
] as const;

export const lightingDirections = [
  { label: "前光", azimuth: 0, elevation: 0 },
  { label: "左光", azimuth: -90, elevation: 0 },
  { label: "右光", azimuth: 90, elevation: 0 },
  { label: "背光", azimuth: -180, elevation: 0 },
  { label: "顶光", azimuth: 0, elevation: 90 },
  { label: "底光", azimuth: 0, elevation: -90 },
] as const;

export function createDefaultLightingSettings(): LightingSettings {
  return {
    azimuth: 0,
    elevation: 25,
    brightness: 55,
    lightColor: "#ffffff",
    rimLight: false,
    rimAzimuth: -180,
    rimElevation: 20,
    rimBrightness: 50,
    rimColor: "#ffffff",
    preset: "",
    smartDesc: "",
  };
}

function normalizeAzimuth(value: number): number {
  return ((value + 180) % 360 + 360) % 360 - 180;
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

function describeLightingDirection(azimuth: number, elevation: number, source: "key" | "rim" = "key"): string {
  const az = normalizeAzimuth(azimuth);
  const el = clamp(elevation, -90, 90);
  const hRad = az * Math.PI / 180;
  const vRad = el * Math.PI / 180;
  const x = Math.cos(vRad) * Math.sin(hRad);
  const y = Math.sin(vRad);
  const z = Math.cos(vRad) * Math.cos(hRad);
  const side = az < 0 ? "LEFT" : "RIGHT";
  const rear = Math.abs(az) > 90;
  const horizontal = az === 0
    ? "on the reference-camera side of the subject"
    : az === -180
      ? "behind the subject, opposite the reference camera"
      : Math.abs(az) === 90
        ? `directly to reference-image ${side} of the subject`
        : `${rear ? "behind the subject" : "on the reference-camera side"}, toward reference-image ${side}`;
  const vertical = el === 0
    ? "at subject-center height"
    : `${Math.abs(el)} degrees ${el > 0 ? "above" : "below"} the horizontal plane through the subject center`;
  const placement = Math.abs(el) === 90
    ? `directly ${el > 0 ? "above" : "below"} the subject center`
    : `${horizontal}, ${vertical}`;
  const effect = rear && Math.abs(el) < 90
    ? "This is backlighting: illuminate surfaces facing this rear source and visible silhouette edges, not frontal fill from the camera side."
    : "Illuminate surfaces facing this source; shadows fall away from the source according to the scene geometry.";
  return `Place the unseen ${source} light source ${placement}, at azimuth ${az} degrees and elevation ${el} degrees. Its normalized source position is (${Number(x.toFixed(3))}, ${Number(y.toFixed(3))}, ${Number(z.toFixed(3))}), where +X is reference-image RIGHT, +Y is UP and +Z points toward the original camera. Light travels FROM this position TOWARD the subject center, not in the named source-side direction. ${effect}`;
}

export function buildLightingPrompt(settings: LightingSettings): string {
  const consistencyPrompt = [
    "Relight the reference image while keeping its original scene, composition, viewpoint and background geometry intact",
    "Retain every person's identity, facial features, hairstyle, clothing, pose and ongoing action",
    "Keep the original subject count, placement and relationships; do not introduce or remove people or objects",
    "Treat all lighting descriptions as illumination effects only; never depict lamps, spotlights, softboxes, reflectors, candles, torches or any lighting equipment",
    "Limit edits to illumination direction, intensity, color, shadow, contrast and atmosphere",
  ].join(". ");
  const presetPrompt = lightingPresets.find(item => item.id === settings.preset)?.prompt ?? "";
  const smartDesc = settings.smartDesc.trim();
  const brightness = clamp(settings.brightness, 0, 100);
  const brightnessPrompt = [
    "very subdued exposure with deep shadows and only faint highlights",
    "restrained brightness with soft highlights and readable dark tones",
    "balanced exposure with natural midtones and preserved highlight detail",
    "bright illumination with open shadows and luminous midtones",
    "intense high-key exposure with radiant highlights and a light overall tone",
  ][Math.min(4, Math.floor(brightness / 20))];
  const rimPrompt = settings.rimLight
    ? `use an independent source for rim and edge highlights where its specified position permits; ${describeLightingDirection(settings.rimAzimuth, settings.rimElevation, "rim")}; rim intensity ${Math.round(settings.rimBrightness)}%${settings.rimColor ? `, tinted toward ${settings.rimColor}` : ""}`
    : "";
  const colorPrompt = settings.lightColor
    ? `tint the key illumination toward ${settings.lightColor}, keeping the subject's original surface colors recognizable`
    : "";
  return [
    consistencyPrompt,
    presetPrompt,
    smartDesc,
    describeLightingDirection(settings.azimuth, settings.elevation),
    brightnessPrompt,
    rimPrompt,
    colorPrompt,
  ].filter(Boolean).join(", ");
}

// 对齐 packages/nodes/imageNode/src/imageMultiAngle.ts 的 10 组真实视角预设
export const multiAnglePresets = [
  { id: "front", label: "正面", settings: { azimuth: 0, elevation: 0 } },
  { id: "back", label: "背面", settings: { azimuth: -180, elevation: 0 } },
  { id: "leftFront", label: "左前", settings: { azimuth: -45, elevation: 0 } },
  { id: "rightFront", label: "右前", settings: { azimuth: 45, elevation: 0 } },
  { id: "left", label: "左侧", settings: { azimuth: -90, elevation: 0 } },
  { id: "right", label: "右侧", settings: { azimuth: 90, elevation: 0 } },
  { id: "leftBack", label: "左后", settings: { azimuth: -135, elevation: 0 } },
  { id: "rightBack", label: "右后", settings: { azimuth: 135, elevation: 0 } },
  { id: "high", label: "俯拍", settings: { azimuth: 0, elevation: 60 } },
  { id: "low", label: "仰拍", settings: { azimuth: 0, elevation: -60 } },
] as const;

export function createDefaultMultiAngleSettings(): MultiAngleSettings {
  return {
    azimuth: 0,
    elevation: 0,
    distance: 4.8,
    lens: "standard",
  };
}

export function getMultiAngleShotLabel(distance: number): string {
  return distance <= 3.5 ? "近景" : distance >= 7 ? "远景" : "中景";
}

export function buildMultiAnglePrompt(settings: MultiAngleSettings): string {
  const az = normalizeAzimuth(settings.azimuth);
  const el = clamp(settings.elevation, -80, 80);
  const distance = clamp(settings.distance, 2, 10);
  const azRad = az * Math.PI / 180;
  const elRad = el * Math.PI / 180;
  const x = distance * Math.cos(elRad) * Math.sin(azRad);
  const y = distance * Math.sin(elRad);
  const z = distance * Math.cos(elRad) * Math.cos(azRad);
  const cameraSide = az < 0 ? "LEFT" : "RIGHT";
  const aimSide = az < 0 ? "RIGHT" : "LEFT";
  const rearView = Math.abs(az) > 90;
  const horizontal = az === 0
    ? "Keep the camera on the original horizontal viewing axis."
    : az === -180
      ? "REVERSE VIEW: move the camera 180 degrees around the subject to the exact opposite side of the original camera. Show the surfaces facing away from the reference camera."
      : rearView
        ? `REAR VIEW relative to the reference camera: orbit ${Math.abs(az)} degrees toward reference-image ${cameraSide}, continuing PAST the side view into the rear hemisphere.`
        : `Move the CAMERA ${Math.abs(az)} degrees around the subject toward the ${cameraSide} edge of the reference image, with its lens aimed ${aimSide} toward the subject center.`;
  const vertical = el === 0
    ? "Keep the original vertical camera angle."
    : `Place the camera ${Math.abs(el)} degrees ${el > 0 ? "above the original viewing plane, aimed DOWN" : "below the original viewing plane, aimed UP"} toward the subject center.`;
  const focalLength = settings.lens === "wide" ? 24 : 50;
  const lensText = settings.lens === "wide" ? "wide-angle lens without fisheye distortion" : "standard lens";
  const visibility = rearView
    ? "Reconstruct the previously unseen surfaces consistently with the reference without copying front details onto the back."
    : "Render the requested viewpoint with corresponding changes to visible surfaces, occlusion and background perspective.";
  return [
    `Photograph the scene in the reference image from a NEW CAMERA POSITION. ${horizontal} ${vertical} Move only the camera; keep the subject and scene in their original world orientation.`,
    `The subject center is (0, 0, 0), the original camera is (0, 0, 4.8), and the new camera is (${Number(x.toFixed(3))}, ${Number(y.toFixed(3))}, ${Number(z.toFixed(3))}), looking at (0, 0, 0).`,
    `Camera distance: ${distance.toFixed(1)} normalized units (${(distance / 4.8).toFixed(2)}x reference distance). Use a ${focalLength}mm equivalent ${lensText}.`,
    `Preserve the same subjects, identities, clothing, colors, materials and visual style. ${visibility} Output one finished image without added cameras, guides or text labels.`,
  ].join("\n");
}

export const aspectOptions: AspectOption[] = [
  { id: "original", label: "原图", ratio: null, iconW: 14, iconH: 14 },
  { id: "16:9", label: "16:9", ratio: 16 / 9, iconW: 16, iconH: 10 },
  { id: "4:3", label: "4:3", ratio: 4 / 3, iconW: 15, iconH: 12 },
  { id: "1:1", label: "1:1", ratio: 1, iconW: 13, iconH: 13 },
  { id: "3:4", label: "3:4", ratio: 3 / 4, iconW: 12, iconH: 15 },
  { id: "9:16", label: "9:16", ratio: 9 / 16, iconW: 10, iconH: 16 },
];

export const markPalette = [
  "#ff4545",
  "#ff9f1a",
  "#ffd60a",
  "#32d74b",
  "#64d2ff",
  "#86c5fa",
  "#ffffff",
  "#14171d",
] as const;
