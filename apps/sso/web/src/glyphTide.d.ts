export interface GlyphTideOptions {
  cell?: number;
  rowRatio?: number;
  size?: number;
  charset?: string;
  font?: string | null;
  weight?: number;
  ink?: string | null;
  glow?: string | null;
  rest?: number;
  peak?: number;
  windSpeed?: number;
  windAngle?: number;
  gustSize?: number;
  flick?: number;
  friction?: number;
  ripple?: number;
  trail?: number;
  calm?: string | Element | null;
  figure?: string | HTMLImageElement | null;
  figureRamp?: string;
  figurePeak?: number;
  figureHover?: number;
  budget?: number;
  maxDpr?: number;
  fps?: number;
}

export interface GlyphTideHandle {
  canvas?: HTMLCanvasElement;
  ripple(x: number, y: number, strength?: number): void;
  set(options: GlyphTideOptions): void;
  destroy(): void;
}

declare const GlyphTide: {
  mount(container: Element, options?: GlyphTideOptions): GlyphTideHandle;
};

export default GlyphTide;
