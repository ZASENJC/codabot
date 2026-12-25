type AMapListener = (event: unknown) => void;

export type AMapCoordinate = [number, number];

export type AMapMapInstance = {
  add: (items: unknown | unknown[]) => void;
  clearMap: () => void;
  destroy: () => void;
  on: (event: string, listener: AMapListener) => void;
  remove: (items: unknown | unknown[]) => void;
  resize?: () => void;
  setFitView: (overlays?: unknown[], immediately?: boolean, padding?: number[]) => void;
  setZoomAndCenter: (zoom: number, center: AMapCoordinate) => void;
};

export type AMapMarkerInstance = {
  on: (event: string, listener: AMapListener) => void;
};

export type AMapPolylineInstance = unknown;
export type AMapDrivingInstance = {
  search: (origin: AMapCoordinate, destination: AMapCoordinate, callback: (status: string, result: unknown) => void) => void;
};
export type AMapGeocoderInstance = {
  getLocation: (address: string, callback: (status: string, result: unknown) => void) => void;
};

export type AMapNamespace = {
  Map: new (container: HTMLElement, options: Record<string, unknown>) => AMapMapInstance;
  Marker: new (options: Record<string, unknown>) => AMapMarkerInstance;
  Polyline: new (options: Record<string, unknown>) => AMapPolylineInstance;
  Driving?: new (options?: Record<string, unknown>) => AMapDrivingInstance;
  Geocoder?: new (options?: Record<string, unknown>) => AMapGeocoderInstance;
  Scale?: new (options?: Record<string, unknown>) => unknown;
  ToolBar?: new (options?: Record<string, unknown>) => unknown;
  plugin?: (names: string[], callback: () => void) => void;
};

declare global {
  interface Window {
    AMap?: AMapNamespace;
    _AMapSecurityConfig?: { securityJsCode?: string };
    __CODA_AMAP_JS_KEY__?: string;
    __CODA_AMAP_SECURITY_CODE__?: string;
  }
}

const scriptId = "coda-amap-jsapi";
let loadPromise: Promise<AMapNamespace> | undefined;

function runtimeValue(name: "VITE_AMAP_JS_KEY" | "VITE_AMAP_SECURITY_CODE"): string {
  const value = import.meta.env[name];
  return typeof value === "string" ? value.trim() : "";
}

function mapKey(): string {
  return runtimeValue("VITE_AMAP_JS_KEY") || window.__CODA_AMAP_JS_KEY__?.trim() || "";
}

function securityCode(): string {
  return runtimeValue("VITE_AMAP_SECURITY_CODE") || window.__CODA_AMAP_SECURITY_CODE__?.trim() || "";
}

export function loadAmap(): Promise<AMapNamespace> {
  if (typeof window === "undefined") return Promise.reject(new Error("AMAP_BROWSER_ONLY"));
  if (window.AMap?.Map) return Promise.resolve(window.AMap);
  if (loadPromise) return loadPromise;

  const key = mapKey();
  if (!key) return Promise.reject(new Error("AMAP_JS_KEY_MISSING"));
  const code = securityCode();
  if (code) window._AMapSecurityConfig = { securityJsCode: code };

  loadPromise = new Promise<AMapNamespace>((resolve, reject) => {
    const existing = document.getElementById(scriptId) as HTMLScriptElement | null;
    const script = existing ?? Object.assign(document.createElement("script"), {
      id: scriptId,
      async: true,
      defer: true,
      src: `https://webapi.amap.com/maps?v=2.0&key=${encodeURIComponent(key)}&plugin=AMap.Scale,AMap.ToolBar,AMap.Driving,AMap.Geocoder`,
    });
    const finish = () => window.AMap?.Map ? resolve(window.AMap) : reject(new Error("AMAP_SDK_EMPTY"));
    script.addEventListener("load", finish, { once: true });
    script.addEventListener("error", () => reject(new Error("AMAP_SDK_LOAD_FAILED")), { once: true });
    if (!existing) document.head.appendChild(script);
    else if (window.AMap?.Map) finish();
  }).catch(error => {
    loadPromise = undefined;
    throw error;
  });
  return loadPromise;
}
