import type {
  PptElementKey,
  PptFillStyle,
  PptPathFillMode,
  PptSlideBackground,
  PptStrokeStyle,
  PptTextBodyIr,
  PptThemePalette,
} from "../types";

export const emuPerPt = 12_700;

export function emuToPt(emu: number): number {
  return Math.round((emu / emuPerPt) * 10) / 10;
}

export function ptToEmu(pt: number): number {
  return Math.round(pt * emuPerPt);
}

export function elementKeyId(key: PptElementKey): string {
  return `${key.shapeId}:${key.order}`;
}

export function textBodyPlainText(tb?: PptTextBodyIr | null): string {
  if (!tb || !tb.paragraphs.length) return "";
  return tb.paragraphs.map(p => p.runs.map(r => r.text).join("")).join("\n");
}

/**
 * 将纯文本按行回写到 TextBodyIr，尽量保留各原有段落与首段字体的排版样式。
 */
export function buildUpdatedTextBody(existing: PptTextBodyIr | null | undefined, plainText: string): PptTextBodyIr {
  const lines = plainText.split("\n");
  const baseParas = existing?.paragraphs ?? [];
  const fallbackPara = baseParas[0];
  const fallbackRun = fallbackPara?.runs[0];

  const paragraphs = lines.map((line, idx) => {
    const srcPara = baseParas[idx] ?? fallbackPara;
    const srcRun = srcPara?.runs[0] ?? fallbackRun;
    return {
      level: srcPara?.level ?? 0,
      align: srcPara?.align ?? "left",
      bullet: srcPara?.bullet ?? null,
      spaceBeforePt: srcPara?.spaceBeforePt ?? 0,
      spaceAfterPt: srcPara?.spaceAfterPt ?? 4,
      lineSpacingPct: srcPara?.lineSpacingPct ?? null,
      marLEmu: srcPara?.marLEmu ?? 0,
      indentEmu: srcPara?.indentEmu ?? 0,
      runs: [
        {
          text: line,
          fontFamily: srcRun?.fontFamily ?? null,
          fontFamilyEa: srcRun?.fontFamilyEa ?? null,
          fontSizePt: srcRun?.fontSizePt ?? 18,
          bold: srcRun?.bold ?? false,
          italic: srcRun?.italic ?? false,
          underline: srcRun?.underline ?? false,
          strike: srcRun?.strike ?? false,
          color: srcRun?.color ?? "#14171D",
          alpha: srcRun?.alpha ?? 1,
        },
      ],
    };
  });

  return {
    anchor: existing?.anchor ?? "top",
    autofit: existing?.autofit ?? "none",
    insetLeftEmu: existing?.insetLeftEmu ?? 91_440,
    insetRightEmu: existing?.insetRightEmu ?? 91_440,
    insetTopEmu: existing?.insetTopEmu ?? 45_720,
    insetBottomEmu: existing?.insetBottomEmu ?? 45_720,
    wrap: existing?.wrap ?? true,
    paragraphs,
  };
}

export function hexToRgba(hex: string, alpha = 1): string {
  const clean = hex.trim().replace(/^#/, "");
  const full = clean.length === 3 ? clean.split("").map(c => c + c).join("") : clean;
  if (full.length !== 6) return hex;
  const r = parseInt(full.slice(0, 2), 16);
  const g = parseInt(full.slice(2, 4), 16);
  const b = parseInt(full.slice(4, 6), 16);
  if ([r, g, b].some(Number.isNaN)) return hex;
  if (alpha >= 0.999) return `rgb(${r}, ${g}, ${b})`;
  return `rgba(${r}, ${g}, ${b}, ${Math.max(0, Math.min(1, alpha)).toFixed(3)})`;
}

export function applyPathFillShade(hex: string, mode: PptPathFillMode): string {
  if (mode === "norm" || mode === "none") return hex;
  const clean = hex.trim().replace(/^#/, "");
  if (clean.length !== 6) return hex;
  let r = parseInt(clean.slice(0, 2), 16);
  let g = parseInt(clean.slice(2, 4), 16);
  let b = parseInt(clean.slice(4, 6), 16);
  if ([r, g, b].some(Number.isNaN)) return hex;
  const mix = (v: number, target: number, ratio: number) => Math.round(v + (target - v) * ratio);
  if (mode === "lighten") {
    r = mix(r, 255, 0.4);
    g = mix(g, 255, 0.4);
    b = mix(b, 255, 0.4);
  } else if (mode === "lightenLess") {
    r = mix(r, 255, 0.2);
    g = mix(g, 255, 0.2);
    b = mix(b, 255, 0.2);
  } else if (mode === "darken") {
    r = mix(r, 0, 0.4);
    g = mix(g, 0, 0.4);
    b = mix(b, 0, 0.4);
  } else if (mode === "darkenLess") {
    r = mix(r, 0, 0.2);
    g = mix(g, 0, 0.2);
    b = mix(b, 0, 0.2);
  }
  const toHex = (n: number) => Math.max(0, Math.min(255, n)).toString(16).padStart(2, "0");
  return `#${toHex(r)}${toHex(g)}${toHex(b)}`;
}

export function backgroundToCss(bg: PptSlideBackground, assetUrls: Record<string, string>): Record<string, string> {
  if (bg.kind === "solid") {
    return { backgroundColor: hexToRgba(bg.color, bg.alpha) };
  }
  if (bg.kind === "linearGradient" && bg.stops.length > 0) {
    const stops = bg.stops
      .map(s => `${hexToRgba(s.color, s.alpha)} ${Math.round(s.position * 100)}%`)
      .join(", ");
    return { background: `linear-gradient(${bg.angleDeg + 90}deg, ${stops})` };
  }
  if (bg.kind === "radialGradient" && bg.stops.length > 0) {
    const stops = bg.stops
      .map(s => `${hexToRgba(s.color, s.alpha)} ${Math.round(s.position * 100)}%`)
      .join(", ");
    return { background: `radial-gradient(circle, ${stops})` };
  }
  if (bg.kind === "image" && assetUrls[bg.assetId]) {
    return {
      backgroundImage: `url("${assetUrls[bg.assetId]}")`,
      backgroundSize: "cover",
      backgroundPosition: "center",
    };
  }
  return { backgroundColor: "#FFFFFF" };
}

export function fillToCss(fill?: PptFillStyle | null): string | undefined {
  if (!fill || fill.kind === "none") return undefined;
  if (fill.kind === "solid") return hexToRgba(fill.color, fill.alpha);
  if (fill.kind === "linearGradient" && fill.stops.length > 0) {
    const stops = fill.stops
      .map(s => `${hexToRgba(s.color, s.alpha)} ${Math.round(s.position * 100)}%`)
      .join(", ");
    return `linear-gradient(${fill.angleDeg + 90}deg, ${stops})`;
  }
  if (fill.kind === "radialGradient" && fill.stops.length > 0) {
    const stops = fill.stops
      .map(s => `${hexToRgba(s.color, s.alpha)} ${Math.round(s.position * 100)}%`)
      .join(", ");
    return `radial-gradient(circle, ${stops})`;
  }
  return undefined;
}

export function strokeDashArray(stroke?: PptStrokeStyle | null, scale = 1): string | undefined {
  if (!stroke) return undefined;
  const w = Math.max(1, (stroke.widthEmu / emuPerPt) * scale);
  const d = stroke.dash.toLowerCase();
  if (d === "dash" || d === "sysdash") return `${w * 4} ${w * 2}`;
  if (d === "dot" || d === "sysdot") return `${w} ${w * 2}`;
  if (d === "dashdot" || d === "sysdashdot") return `${w * 4} ${w * 2} ${w} ${w * 2}`;
  if (d === "lgdash") return `${w * 7} ${w * 3}`;
  return undefined;
}

export function themeSwatches(palette?: PptThemePalette | null): Array<{ label: string; color: string }> {
  if (!palette) return [];
  return [
    { label: "深色 1", color: palette.dk1 },
    { label: "浅色 1", color: palette.lt1 },
    { label: "深色 2", color: palette.dk2 },
    { label: "浅色 2", color: palette.lt2 },
    { label: "主题色 1", color: palette.accent1 },
    { label: "主题色 2", color: palette.accent2 },
    { label: "主题色 3", color: palette.accent3 },
    { label: "主题色 4", color: palette.accent4 },
    { label: "主题色 5", color: palette.accent5 },
    { label: "主题色 6", color: palette.accent6 },
  ];
}

export interface PresetCategory {
  id: string;
  label: string;
  presets: string[];
}

export const presetLabelMap: Record<string, string> = {
  rect: "矩形",
  roundRect: "圆角矩形",
  ellipse: "椭圆",
  triangle: "三角形",
  rtTriangle: "直角三角形",
  diamond: "菱形",
  parallelogram: "平行四边形",
  trapezoid: "梯形",
  pentagon: "五边形",
  hexagon: "六边形",
  heptagon: "七边形",
  octagon: "八边形",
  plus: "十字形",
  heart: "心形",
  cloud: "云形",
  cube: "立方体",
  can: "圆柱体",
  donut: "圆环",
  frame: "空心框",
  rightArrow: "右箭头",
  leftArrow: "左箭头",
  upArrow: "上箭头",
  downArrow: "下箭头",
  leftRightArrow: "左右箭头",
  upDownArrow: "上下箭头",
  chevron: "燕尾箭头",
  homePlate: "五角箭头",
  curvedRightArrow: "弧形右箭头",
  curvedLeftArrow: "弧形左箭头",
  wedgeRectCallout: "矩形标注",
  wedgeRoundRectCallout: "圆角标注",
  wedgeEllipseCallout: "椭圆标注",
  cloudCallout: "云形标注",
  star4: "四角星",
  star5: "五角星",
  star6: "六角星",
  star8: "八角星",
  ribbon: "丝带",
  ribbon2: "上卷丝带",
  line: "直线",
  straightConnector1: "连接线",
  bentConnector3: "折线连接符",
  curvedConnector3: "曲线连接符",
  flowChartProcess: "流程",
  flowChartDecision: "判断",
  flowChartTerminator: "起止",
  flowChartDocument: "文档",
  flowChartInputOutput: "数据",
  flowChartMagneticDisk: "数据库",
};

export function presetDisplayName(name: string): string {
  return presetLabelMap[name] ?? name;
}

const featuredBasic = [
  "rect",
  "roundRect",
  "ellipse",
  "triangle",
  "diamond",
  "parallelogram",
  "trapezoid",
  "hexagon",
  "octagon",
  "plus",
  "cloud",
  "heart",
  "cube",
  "can",
  "donut",
  "frame",
];

export function categorizePresets(allNames: string[]): PresetCategory[] {
  const names = allNames.length > 0 ? allNames : Object.keys(presetLabelMap);
  const used = new Set<string>();
  const pick = (list: string[]) => {
    const out: string[] = [];
    for (const item of list) {
      if (names.includes(item) && !used.has(item)) {
        used.add(item);
        out.push(item);
      }
    }
    return out;
  };
  const match = (re: RegExp) => {
    const out: string[] = [];
    for (const n of names) {
      if (!used.has(n) && re.test(n)) {
        used.add(n);
        out.push(n);
      }
    }
    return out;
  };

  const categories: PresetCategory[] = [
    { id: "common", label: "常用形状", presets: pick(featuredBasic) },
    { id: "arrows", label: "箭头", presets: match(/Arrow|chevron|homePlate|notchedRight|stripedRight|bentUp|uturn/i) },
    { id: "callouts", label: "标注与对话", presets: match(/Callout|accentCallout|borderCallout/i) },
    { id: "stars", label: "星形与旗帜", presets: match(/^star|ribbon|wave|banner|scroll|sun|moon|lightning/i) },
    { id: "flowchart", label: "流程图", presets: match(/^flowChart/i) },
    { id: "lines", label: "线条与连接符", presets: match(/^line|Connector|arc$|brace|bracket|math/i) },
    { id: "others", label: "全部其他", presets: names.filter(n => !used.has(n)) },
  ];

  return categories.filter(c => c.presets.length > 0);
}
