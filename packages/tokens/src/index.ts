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
  durationSpringSnappy: 320,
  durationSpringGentle: 460,
  durationSpringPlayful: 500,
  durationShimmer: 1800,
  durationPulse: 1600,
  easeStandard: "cubic-bezier(0.2, 0, 0, 1)",
  easeEnter: "cubic-bezier(0, 0, 0, 1)",
  easeExit: "cubic-bezier(0.3, 0, 1, 1)",
  easeOutExpo: "cubic-bezier(0.16, 1, 0.3, 1)",
  easeInOut: "cubic-bezier(0.65, 0, 0.35, 1)",
  springSnappy: "linear(0, 0.0862, 0.2689, 0.4704, 0.6501, 0.7914, 0.8923, 0.958, 0.9965, 1.0157, 1.0227, 1.0226, 1.019, 1.0144, 1.0099, 1.0062, 1)",
  springGentle: "linear(0, 0.0923, 0.2761, 0.4679, 0.6321, 0.7586, 0.8493, 0.9107, 0.9503, 0.9745, 0.9885, 0.9961, 0.9999, 1.0014, 1.0018, 1.0017, 1)",
  springPlayful: "linear(0, 0.0973, 0.3033, 0.5277, 0.7221, 0.8677, 0.9634, 1.0176, 1.0416, 1.0463, 1.0406, 1.0307, 1.0204, 1.0117, 1.0053, 1.0012, 0.9989, 0.998, 1)",
} as const;

export const uiBrandHex = {
  light: "#C03E35",
  dark: "#D14D41",
  fill: "#AF3029",
} as const;
