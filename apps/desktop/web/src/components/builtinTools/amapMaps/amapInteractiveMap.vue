<template>
  <div class="interactiveMap" :class="`interactiveMap-${status}`" role="application" :aria-label="ariaLabel">
    <div ref="mapElement" class="amapSdkCanvas" aria-hidden="true" />
    <div v-if="status === 'loading'" class="mapLoading" aria-hidden="true"><span /></div>
    <slot v-if="status === 'error'" name="fallback" />
    <div v-if="status === 'error'" class="mapStatus" role="status">地图交互暂不可用</div>
    <span v-if="status === 'ready'" class="mapAttribution">高德</span>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { loadAmap, type AMapCoordinate, type AMapMapInstance, type AMapMarkerInstance, type AMapNamespace } from "./amapMapLoader";

type MapPoint = { key: string; label: string; coordinate: AMapCoordinate };

const props = withDefaults(defineProps<{
  ariaLabel: string;
  points?: MapPoint[];
  activeKey?: string;
  routeCoordinates?: AMapCoordinate[];
  center?: AMapCoordinate;
  zoom?: number;
}>(), { points: () => [] });

const emit = defineEmits<{
  ready: [];
  error: [reason: string];
  select: [key: string];
  mapClick: [];
}>();

const mapElement = ref<HTMLElement>();
const status = ref<"loading" | "ready" | "error">("loading");
let amap: AMapNamespace | undefined;
let map: AMapMapInstance | undefined;
let markers: AMapMarkerInstance[] = [];
let resizeObserver: ResizeObserver | undefined;
let activeRouteCoordinates: AMapCoordinate[] = [];

function escapeAttribute(value: string): string {
  return value.replace(/[&<>"']/g, character => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" })[character] ?? character);
}

function markerContent(label: string, index: number, accent: "blue" | "green" | "red" = "blue"): string {
  const color = accent === "green" ? "#20a875" : accent === "red" ? "#e85b62" : "#2878f0";
  return `<button type="button" aria-label="${escapeAttribute(label)}" style="display:grid;place-items:center;width:28px;height:28px;padding:0;border:2px solid #fff;border-radius:50% 50% 50% 4px;background:${color};box-shadow:0 2px 8px rgba(15,39,59,.28);color:#fff;font:600 12px/1 -apple-system,BlinkMacSystemFont,Segoe UI,sans-serif;transform:rotate(-45deg);cursor:pointer"><span style="transform:rotate(45deg)">${index}</span></button>`;
}

function clearOverlays() {
  if (!map) return;
  map.clearMap();
  markers = [];
}

function addOverlays() {
  const api = amap;
  if (!map || !api) return;
  clearOverlays();
  const overlays: unknown[] = [];
  const routeCoordinates = activeRouteCoordinates;
  if (routeCoordinates.length >= 2) {
    const route = new api.Polyline({
      path: routeCoordinates,
      strokeColor: "#2878f0",
      strokeWeight: 5,
      strokeOpacity: 0.94,
      lineJoin: "round",
      lineCap: "round",
      showDir: true,
      zIndex: 40,
    });
    overlays.push(route);
    const origin = new api.Marker({
      position: routeCoordinates[0],
      anchor: "bottom-center",
      content: markerContent("起点", 1, "green"),
      zIndex: 60,
    });
    const destination = new api.Marker({
      position: routeCoordinates.at(-1),
      anchor: "bottom-center",
      content: markerContent("终点", 2, "red"),
      zIndex: 60,
    });
    markers.push(origin, destination);
    origin.on("click", () => emit("select", "origin"));
    destination.on("click", () => emit("select", "destination"));
    overlays.push(origin, destination);
  } else {
    props.points.forEach((point, index) => {
      const marker = new api.Marker({
        position: point.coordinate,
        anchor: "bottom-center",
        content: markerContent(point.label, index + 1),
        zIndex: 50 + (props.points.length - index),
      });
      marker.on("click", () => emit("select", point.key));
      markers.push(marker);
      overlays.push(marker);
    });
  }
  if (overlays.length) {
    map.add(overlays);
    map.setFitView(overlays, false, [38, 28, 38, 28]);
  }
}

function coordinate(value: unknown): AMapCoordinate | undefined {
  if (Array.isArray(value) && value.length >= 2) {
    const lng = Number(value[0]); const lat = Number(value[1]);
    return Number.isFinite(lng) && Number.isFinite(lat) ? [lng, lat] : undefined;
  }
  if (!value || typeof value !== "object") return;
  const row = value as { lng?: unknown; lat?: unknown; getLng?: () => number; getLat?: () => number };
  const lng = Number(row.lng ?? row.getLng?.()); const lat = Number(row.lat ?? row.getLat?.());
  return Number.isFinite(lng) && Number.isFinite(lat) ? [lng, lat] : undefined;
}

function refineDrivingRoute() {
  if (!amap?.Driving || activeRouteCoordinates.length !== 2) return;
  const [origin, destination] = activeRouteCoordinates;
  const driving = new amap.Driving({ hideMarkers: true, autoFitView: false });
  driving.search(origin, destination, (_status, result) => {
    const routes = result && typeof result === "object" ? (result as { routes?: unknown[] }).routes : undefined;
    const steps = routes?.[0] && typeof routes[0] === "object" ? (routes[0] as { steps?: unknown[] }).steps ?? [] : [];
    const path = steps.flatMap(step => {
      if (!step || typeof step !== "object") return [];
      const values = (step as { path?: unknown; polyline?: unknown }).path ?? (step as { polyline?: unknown }).polyline;
      return Array.isArray(values) ? values.map(coordinate).filter((point): point is AMapCoordinate => Boolean(point)) : [];
    });
    if (path.length < 2 || !map) return;
    activeRouteCoordinates = path;
    addOverlays();
  });
}

function renderMap() {
  if (!map) return;
  const center = props.center ?? props.points[0]?.coordinate ?? props.routeCoordinates?.[0];
  if (center) map.setZoomAndCenter(props.zoom ?? 13, center);
  addOverlays();
  focusPoint(props.activeKey);
}

function focusPoint(key: string | undefined) {
  if (!map || !key) return;
  const point = props.points.find(item => item.key === key);
  if (point) map.setZoomAndCenter(Math.max(props.zoom ?? 13, 15), point.coordinate);
}

async function mountMap() {
  if (!mapElement.value) return;
  try {
    amap = await loadAmap();
    if (!mapElement.value) return;
    activeRouteCoordinates = props.routeCoordinates ?? [];
    map = new amap.Map(mapElement.value, {
      zoom: props.zoom ?? 13,
      center: props.center ?? props.points[0]?.coordinate ?? props.routeCoordinates?.[0],
      resizeEnable: true,
      viewMode: "2D",
      showLabel: true,
      zooms: [3, 20],
      doubleClickZoom: true,
    });
    map.on("click", () => emit("mapClick"));
    if (amap.plugin) {
      amap.plugin(["AMap.Scale", "AMap.ToolBar"], () => {
        if (!map || !amap) return;
        const controls = [
          amap.Scale ? new amap.Scale({ position: "LB" }) : undefined,
          amap.ToolBar ? new amap.ToolBar({ position: "RB", liteStyle: true }) : undefined,
        ].filter(Boolean);
        if (controls.length) map.add(controls);
      });
    }
    renderMap();
    refineDrivingRoute();
    resizeObserver = new ResizeObserver(() => map?.resize?.());
    resizeObserver.observe(mapElement.value);
    status.value = "ready";
    emit("ready");
  } catch (error) {
    status.value = "error";
    emit("error", error instanceof Error ? error.message : "AMAP_SDK_LOAD_FAILED");
  }
}

watch(() => [props.points, props.routeCoordinates, props.center, props.zoom], () => {
  if (status.value === "ready") {
    activeRouteCoordinates = props.routeCoordinates ?? [];
    renderMap();
    refineDrivingRoute();
  }
}, { deep: true });

watch(() => props.activeKey, key => {
  if (status.value !== "ready" || !map || !key) return;
  focusPoint(key);
});

onMounted(mountMap);
onBeforeUnmount(() => {
  resizeObserver?.disconnect();
  map?.destroy();
  map = undefined;
  amap = undefined;
});
</script>

<style scoped lang="scss">
.interactiveMap { position: relative; height: 100%; overflow: hidden; background: #dfeaf0; }
.amapSdkCanvas { position: absolute; inset: 0; }
.interactiveMap-loading .amapSdkCanvas { opacity: 0; }
.mapLoading { position: absolute; inset: 0; display: grid; place-items: center; background: linear-gradient(135deg, rgba(232,241,246,.92), rgba(204,224,231,.76)); }
.mapLoading span { width: 28px; height: 28px; border: 3px solid rgba(40,120,240,.22); border-top-color: #2878f0; border-radius: 50%; animation: mapSpin .8s linear infinite; }
.mapStatus { position: absolute; right: 10px; bottom: 10px; padding: 4px 8px; border-radius: 999px; background: rgba(255,255,255,.86); color: #55717a; font-size: 11px; -webkit-backdrop-filter: blur(8px); backdrop-filter: blur(8px); }
.mapAttribution { position: absolute; right: 8px; bottom: 7px; padding: 3px 7px; border-radius: 999px; background: rgba(255,255,255,.82); color: #496872; font-size: 10px; pointer-events: none; }
@keyframes mapSpin { to { transform: rotate(360deg); } }
</style>
