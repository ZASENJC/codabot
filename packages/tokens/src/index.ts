export const nodeColorCount = 12;

export function nodeColorIndex(serial: number, colorIndex?: number): number {
  if (typeof colorIndex === "number" && Number.isInteger(colorIndex) && colorIndex >= 0 && colorIndex < nodeColorCount) {
    return colorIndex;
  }
  const normalized = Math.max(1, Math.floor(serial));
  return ((normalized - 1) * 5) % nodeColorCount;
}

// Coda for Science 异构多模型圆桌席位默认色板索引（蓝 / 翠绿 / 琥珀 / 紫，docs/designSystem.md §3.1）
export const scienceSeatColorIndices = [8, 4, 0, 10] as const;

export function scienceSeatColorIndex(seatOrder: number): number {
  if (seatOrder >= 0 && seatOrder < scienceSeatColorIndices.length) {
    return scienceSeatColorIndices[seatOrder]!;
  }
  return nodeColorIndex(seatOrder + 1);
}

export const uiZIndex = {
  canvasOverlay: 10,
  canvasControls: 20,
  floatingPanel: 30,
  sticky: 40,
  drag: 50,
  modeLayer: 1000,
  modeSwitch: 1001,
  modeOverlay: 1500,
  dialogBase: 2000,
  popover: 2050,
  notification: 2100,
  windowControls: 2200,
  transitionMask: 3000,
} as const;

export const uiMotion = {
  durationInstant: 80,
  durationFast: 140,
  durationBase: 200,
  durationSlow: 280,
  durationFold: 380,
  durationPress: 90,
  durationEffects: 230,
  durationSpringSnappy: 180,
  durationSpringGentle: 370,
  durationSpringBouncy: 430,
  durationSpringPlayful: 370,
  durationSpringPress: 350,
  durationShimmer: 1800,
  durationPulse: 1600,
  easeStandard: "cubic-bezier(0.2, 0, 0, 1)",
  easeEnter: "cubic-bezier(0, 0, 0, 1)",
  easeExit: "cubic-bezier(0.3, 0, 1, 1)",
  easeOutExpo: "cubic-bezier(0.16, 1, 0.3, 1)",
  easeInOut: "cubic-bezier(0.65, 0, 0.35, 1)",
  springSnappy: "linear(0, 0.0592, 0.185, 0.3314, 0.4733, 0.5985, 0.7025, 0.7853, 0.8488, 0.8963, 0.9308, 0.9552, 0.9721, 0.9834, 0.9908, 0.9955, 0.9983, 0.9999, 1)",
  springGentle: "linear(0, 0.0517, 0.1666, 0.3058, 0.4424, 0.5659, 0.671, 0.7577, 0.8251, 0.8768, 0.9154, 0.9435, 0.9637, 0.9776, 0.987, 0.9931, 0.997, 0.9993, 1)",
  springBouncy: "linear(0, 0.0871, 0.267, 0.4591, 0.6336, 0.7714, 0.871, 0.9364, 0.9776, 1.0004, 1.011, 1.0144, 1.0138, 1.0114, 1.0086, 1.0059, 1.0038, 1.0022, 1)",
  springPlayful: "linear(0, 0.0829, 0.2674, 0.4774, 0.6823, 0.8499, 0.9706, 1.046, 1.0836, 1.0933, 1.0856, 1.0684, 1.0482, 1.0292, 1.0136, 1.0028, 0.9957, 0.9922, 0.9913, 0.992, 0.9937, 0.9955, 0.9973, 0.9987, 1)",
  springPress: "linear(0, 0.1465, 0.4459, 0.7576, 0.9921, 1.1214, 1.162, 1.1423, 1.0941, 1.0431, 1.0042, 0.9815, 0.9738, 0.9764, 0.984, 0.9924, 0.9989, 1.0028, 1.0042, 1.0039, 1.0027, 1.0014, 1)",
  easeEffects: "linear(0, 0.1446, 0.3798, 0.5881, 0.7396, 0.8406, 0.9038, 0.9434, 0.9671, 0.9809, 0.9891, 0.9938, 0.9965, 0.998, 1)",
  glowBreath: 5000,
  glowComet: 1800,
  glowCometEase: "cubic-bezier(0.45, 0.05, 0.35, 1)",
  glowLevel: 500,
  glowSpread: 900,
  glowFade: 900,
  glowBloom: 900,
} as const;

// Coda Blue（docs/designSystem.md §2.3、D58）：light / dark 为图形色 --uiBrand，fill 为两模式共用的点火填充，onFill 为其上文字。
export const uiBrandHex = {
  light: "#2F8ADC",
  dark: "#86C5FA",
  fill: "#86C5FA",
  onFill: "#0B233B",
} as const;
