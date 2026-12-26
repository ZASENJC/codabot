<template>
  <article class="amapCard" :data-kind="view.kind">
    <header class="amapHeader">
      <span class="amapIcon" aria-hidden="true"><component :is="view.icon" :size="18" /></span>
      <h3>{{ view.title }}</h3>
      <span v-if="view.badge" class="amapBadge">{{ view.badge }}</span>
    </header>

    <section v-if="view.kind === 'place'" class="amapBody">
      <div class="mapShell">
        <amapInteractiveMap
          v-if="interactivePlaceCoordinates.length"
          :ariaLabel="view.items.length > 1 ? '地点分布地图' : '地点地图'"
          :points="interactivePlaceCoordinates"
          :active-key="activePlaceKey"
          :center="view.tileMap?.center"
          :zoom="view.tileMap?.zoom"
          @select="selectPlace"
        >
          <template #fallback>
            <amapStaticMap v-if="view.tileMap" ariaLabel="地点分布地图" :tile-map="view.tileMap" :points="view.mapPoints" />
          </template>
        </amapInteractiveMap>
        <amapStaticMap v-else-if="view.tileMap" ariaLabel="地点地图" :tile-map="view.tileMap" :points="view.mapPoints" />
        <div v-else class="mapFallback" aria-label="没有坐标的地点结果"><icon-map-pin :size="24" aria-hidden="true" /></div>
      </div>
      <div v-if="selectedPlace" class="placeFocus">
        <span class="focusIndex">{{ selectedPlace.index }}</span>
        <div><strong>{{ selectedPlace.name }}</strong><span v-if="selectedPlace.address">{{ selectedPlace.address }}</span></div>
      </div>
      <div v-if="view.carouselItems.length" class="railSection">
        <div class="railHeader"><span>{{ view.carouselLabel }}</span><div class="railButtons"><button type="button" aria-label="向左滚动" @click="scrollRail(placeRail, -1)">‹</button><button type="button" aria-label="向右滚动" @click="scrollRail(placeRail, 1)">›</button></div></div>
        <div ref="placeRail" class="contentRail" @wheel="onRailWheel">
          <button v-for="item in view.carouselItems" :key="item.key" type="button" class="railCard" :class="{ selected: item.placeKey === activePlaceKey }" @click="selectPlace(item.placeKey)">
            <span v-if="item.url" class="railImage"><img :src="item.url" :alt="item.name" loading="lazy" /></span>
            <span v-else class="railImage railImageEmpty"><icon-map-pin :size="22" aria-hidden="true" /></span>
            <span class="railCopy"><strong>{{ item.name }}</strong><span v-if="item.address">{{ item.address }}</span><small v-if="item.detail">{{ item.detail }}</small></span>
          </button>
        </div>
      </div>
    </section>

    <section v-else-if="view.kind === 'route'" class="amapBody">
      <div class="mapShell">
        <amapInteractiveMap
          v-if="view.routeCoordinates.length"
          ariaLabel="路线地图"
          :route-coordinates="view.routeCoordinates"
          :center="view.tileMap?.center"
          :zoom="view.tileMap?.zoom"
          @select="selectRouteMarker"
        >
          <template #fallback>
            <amapStaticMap v-if="view.tileMap" ariaLabel="路线地图" :tile-map="view.tileMap" :route-points="view.routePoints" :route-path="view.routePath" />
          </template>
        </amapInteractiveMap>
        <amapStaticMap v-else-if="view.tileMap" ariaLabel="路线地图" :tile-map="view.tileMap" :route-points="view.routePoints" :route-path="view.routePath" />
        <div v-else class="mapFallback" aria-label="没有坐标的路线结果"><icon-route :size="24" aria-hidden="true" /></div>
      </div>
      <div class="routeSummary"><div class="routeEndpoint" :class="{ selected: activeRouteMarker === 'origin' }"><span class="endpointDot origin" />{{ view.origin }}</div><span class="routeArrow" aria-hidden="true">→</span><div class="routeEndpoint" :class="{ selected: activeRouteMarker === 'destination' }"><span class="endpointDot destination" />{{ view.destination }}</div></div>
      <div class="routeStats"><div v-for="stat in view.stats" :key="stat.label" class="statPill"><strong>{{ stat.value }}</strong><span>{{ stat.label }}</span></div></div>
    </section>

    <section v-else class="amapBody">
      <div class="weatherCurrent"><strong>{{ view.weatherCurrent }}</strong><span>{{ view.weatherPlace }}</span></div>
      <div v-if="view.weatherItems.length" ref="weatherRail" class="contentRail weatherRail" @wheel="onRailWheel"><div v-for="item in view.weatherItems" :key="item.key" class="stepCard weatherCard"><span>{{ item.day }}</span><strong>{{ item.weather }}</strong><small>{{ item.temperature }}</small></div></div>
    </section>
  </article>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconCloud, IconMapPin, IconRoute, IconSearch } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import amapInteractiveMap from "./amapInteractiveMap.vue";
import amapStaticMap from "./amapStaticMap.vue";
import { loadAmap } from "./amapMapLoader";
import { isLinux } from "@/lib/platform";

const props = defineProps<{ tool: AgentToolCall }>();
type RecordValue = Record<string, unknown>;
type Coordinate = [number, number];
type PlaceItem = { key: string; index: number; name: string; address?: string; detail?: string; lng?: number; lat?: number; photos: string[] };
type MapPoint = { key: string; label: string; x: number; y: number };
type CarouselItem = { key: string; placeKey: string; name: string; address: string; detail?: string; url?: string };
type TileMap = { tiles: { key: string; url: string }[]; zoom: number; center: Coordinate; originX: number; originY: number; width: number; height: number };
type WeatherItem = { key: string; day: string; weather: string; temperature: string };
type View = {
  kind: "place" | "route" | "weather";
  title: string;
  badge?: string;
  icon: typeof IconMapPin;
  placeName?: string;
  address?: string;
  coordinate?: string;
  meta: string[];
  items: PlaceItem[];
  origin: string;
  destination: string;
  stats: { label: string; value: string }[];
  steps: string[];
  weatherCurrent: string;
  weatherPlace: string;
  weatherItems: WeatherItem[];
  mapPoints: MapPoint[];
  tileMap?: TileMap;
  mapCoordinates: { key: string; label: string; coordinate: Coordinate }[];
  routeCoordinates: Coordinate[];
  routePoints: MapPoint[];
  routePath: string;
  carouselLabel: string;
  carouselItems: CarouselItem[];
};

const activePlaceKey = ref("");
const activeRouteMarker = ref("");
const geocodedPlaceCoordinates = ref<{ key: string; label: string; coordinate: Coordinate }[]>([]);
const placeRail = ref<HTMLElement>();
const weatherRail = ref<HTMLElement>();

function record(value: unknown): RecordValue | undefined {
  return value && typeof value === "object" && !Array.isArray(value) ? value as RecordValue : undefined;
}
function text(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value.trim() : typeof value === "number" ? String(value) : undefined;
}
function parse(value: unknown, depth = 0): unknown {
  if (depth > 5 || value === undefined || value === null) return value;
  if (typeof value !== "string") return value;
  const trimmed = value.trim();
  if (!trimmed) return value;
  try { return parse(JSON.parse(trimmed), depth + 1); } catch { return value; }
}
function findPayload(value: unknown, depth = 0): RecordValue | undefined {
  if (depth > 5) return;
  const parsed = parse(value, depth);
  const object = record(parsed);
  if (!object) {
    if (Array.isArray(parsed)) for (const item of parsed) { const hit = findPayload(item, depth + 1); if (hit) return hit; }
    return;
  }
  if (object.text !== undefined) return findPayload(object.text, depth + 1) ?? object;
  if (object.data && record(object.data)) return findPayload(object.data, depth + 1) ?? object;
  if (object.content && Array.isArray(object.content)) return findPayload(object.content, depth + 1) ?? object;
  if (object.structuredContent) return findPayload(object.structuredContent, depth + 1) ?? object;
  return object;
}
function first(...values: unknown[]) { return values.map(text).find(Boolean) ?? ""; }
function list(value: unknown): unknown[] { return Array.isArray(value) ? value : []; }
function formatDistance(value: unknown) {
  const raw = Number(value);
  if (!Number.isFinite(raw)) return text(value) ?? "";
  return raw >= 1000 ? `${(raw / 1000).toFixed(raw >= 10000 ? 0 : 1)} 公里` : `${Math.round(raw)} 米`;
}
function formatDuration(value: unknown) {
  const raw = Number(value);
  if (!Number.isFinite(raw)) return text(value) ?? "";
  const minutes = Math.round(raw / 60);
  return minutes >= 60 ? `${Math.floor(minutes / 60)} 小时 ${minutes % 60} 分钟` : `${minutes} 分钟`;
}
function coordinatePair(value: unknown): [number, number] | undefined {
  if (typeof value === "string") {
    const match = /(-?\d+(?:\.\d+)?)\s*,\s*(-?\d+(?:\.\d+)?)/.exec(value);
    if (match) return [Number(match[1]), Number(match[2])];
  }
  const row = record(value);
  const lng = Number(row?.lng ?? row?.lon ?? row?.longitude);
  const lat = Number(row?.lat ?? row?.latitude);
  return Number.isFinite(lng) && Number.isFinite(lat) ? [lng, lat] : undefined;
}
function isCoordinatePair(value: [number, number] | undefined): value is [number, number] {
  if (!value) return false;
  return value[0] >= 70 && value[0] <= 140 && value[1] >= 0 && value[1] <= 60;
}
function findCoordinate(value: unknown, depth = 0): [number, number] | undefined {
  if (depth > 5) return;
  const direct = coordinatePair(value);
  if (isCoordinatePair(direct)) return direct;
  const parsed = parse(value, depth);
  if (Array.isArray(parsed)) {
    for (const item of parsed) {
      const hit = findCoordinate(item, depth + 1);
      if (hit) return hit;
    }
    return;
  }
  const object = record(parsed);
  if (!object) return;
  for (const key of ["location", "center", "origin", "destination", "coordinate", "polyline"]) {
    const hit = findCoordinate(object[key], depth + 1);
    if (hit) return hit;
  }
  for (const value of Object.values(object)) {
    const hit = findCoordinate(value, depth + 1);
    if (hit) return hit;
  }
}
function mapPoints(points: { key: string; label: string; coordinate?: [number, number] }[]): MapPoint[] {
  const valid = points.filter(point => point.coordinate);
  if (!valid.length) return [];
  const lngs = valid.map(point => point.coordinate![0]);
  const lats = valid.map(point => point.coordinate![1]);
  const minLng = Math.min(...lngs); const maxLng = Math.max(...lngs); const minLat = Math.min(...lats); const maxLat = Math.max(...lats);
  const lngSpan = Math.max(maxLng - minLng, 0.001); const latSpan = Math.max(maxLat - minLat, 0.001);
  return valid.map(point => ({ key: point.key, label: point.label, x: 12 + ((point.coordinate![0] - minLng) / lngSpan) * 76, y: 50 - ((point.coordinate![1] - minLat) / latSpan) * 38 }));
}
function routePath(points: MapPoint[]): string {
  return points.map((point, index) => `${index ? "L" : "M"}${point.x} ${point.y}`).join(" ");
}
function photos(value: unknown, depth = 0): string[] {
  if (depth > 4 || value === undefined || value === null) return [];
  if (typeof value === "string") return /^https?:\/\//i.test(value.trim()) ? [value.trim()] : [];
  if (Array.isArray(value)) return [...new Set(value.flatMap(item => photos(item, depth + 1)))];
  const row = record(value);
  if (!row) return [];
  const direct = [row.url, row.urlM, row.urlL, row.image, row.imageUrl, row.src, row.originUrl]
    .map(text).filter((url): url is string => Boolean(url && /^https?:\/\//i.test(url)));
  const nested = [row.photos, row.photo, row.images, row.picture, row.pictures, row.business]
    .flatMap(item => photos(item, depth + 1));
  return [...new Set([...direct, ...nested])];
}
function tileMap(coordinates: [number, number][]): TileMap | undefined {
  const valid = coordinates.filter(isCoordinatePair);
  if (!valid.length) return;
  const centerLng = valid.reduce((sum, point) => sum + point[0], 0) / valid.length;
  const centerLat = valid.reduce((sum, point) => sum + point[1], 0) / valid.length;
  const span = Math.max(Math.max(...valid.map(point => Math.abs(point[0] - centerLng))), Math.max(...valid.map(point => Math.abs(point[1] - centerLat))), 0.002);
  const zoom = Math.min(17, Math.max(10, Math.floor(Math.log2(100 / (span * 2.2)))));
  const scale = 2 ** zoom;
  const x = Math.floor(((centerLng + 180) / 360) * scale);
  const latitude = Math.max(-85.05112878, Math.min(85.05112878, centerLat));
  const y = Math.floor((1 - Math.asinh(Math.tan(latitude * Math.PI / 180)) / Math.PI) / 2 * scale);
  const tiles = [];
  for (let row = -1; row <= 0; row += 1) {
    for (let column = -1; column <= 1; column += 1) {
      const tileX = (x + column + scale) % scale;
      const tileY = Math.max(0, Math.min(scale - 1, y + row));
      const shard = ((Math.abs(tileX + tileY) % 4) + 1).toString().padStart(2, "0");
      tiles.push({
        key: `${zoom}-${tileX}-${tileY}`,
        url: `https://wprd${shard}.is.autonavi.com/appmaptile?lang=zh_cn&size=1&scl=1&style=7&x=${tileX}&y=${tileY}&z=${zoom}`,
      });
    }
  }
  return { tiles, zoom, center: [centerLng, centerLat] as Coordinate, originX: (x - 1) * 256, originY: (y - 1) * 256, width: 768, height: 512 };
}
function tileWorldPoint(coordinate: [number, number], zoom: number): [number, number] {
  const scale = 2 ** zoom;
  const x = ((coordinate[0] + 180) / 360) * scale * 256;
  const latitude = Math.max(-85.05112878, Math.min(85.05112878, coordinate[1]));
  const y = (1 - Math.asinh(Math.tan(latitude * Math.PI / 180)) / Math.PI) / 2 * scale * 256;
  return [x, y];
}
function tilePoints(points: { key: string; label: string; coordinate: [number, number] }[], map: TileMap): MapPoint[] {
  return points.map(point => {
    const [x, y] = tileWorldPoint(point.coordinate, map.zoom);
    return { key: point.key, label: point.label, x: ((x - map.originX) / map.width) * 100, y: ((y - map.originY) / map.height) * 66 };
  });
}

const view = computed<View>(() => {
  const name = props.tool.name;
  const raw = findPayload(props.tool.result) ?? {};
  const details = record(raw.details) ?? raw;
  const source = findPayload(raw) ?? raw;
  if (name === "localWeather" || name.includes("weather") || details.toolName === "maps_weather") {
    const forecasts = list(source.forecasts ?? source.casts ?? source.weather);
    return {
      kind: "weather", title: "天气概览", badge: first(source.city, source.province), icon: IconCloud,
      meta: [], items: [], origin: "", destination: "", stats: [], steps: [], placeName: "", address: "", coordinate: "",
      mapPoints: [], mapCoordinates: [], routeCoordinates: [], routePoints: [], routePath: "", carouselLabel: "", carouselItems: [], tileMap: undefined,
      weatherCurrent: [text(source.weather), text(source.temperature) && `${text(source.temperature)}°`].filter(Boolean).join(" ") || first(source.report) || "天气数据已返回",
      // 天气来源要求署名。
      weatherPlace: [first(source.city, source.province, source.adcode), text(source.source)].filter(Boolean).join(" · "),
      weatherItems: forecasts.slice(0, 5).map((item, index) => { const row = record(item) ?? {}; return { key: String(index), day: first(row.date, row.week, row.day) || `第 ${index + 1} 天`, weather: first(row.dayweather, row.weather, row.dayWeather), temperature: first(row.daytemp, row.temperature, row.nighttemp) }; }),
    };
  }
  if (name === "planRoute") {
    const from = record(source.origin) ?? {};
    const to = record(source.destination) ?? {};
    const labels: Record<string, string> = { driving: "驾车", transit: "公共交通", walking: "步行", cycling: "骑行" };
    const plans = list(source.routes).map(item => record(item) ?? {});
    const routeCoordinates = [from.location, to.location].map(coordinatePair).filter((point): point is Coordinate => Boolean(point));
    const routeTileMap = tileMap(routeCoordinates);
    const routePointData = routeCoordinates.map((coordinate, index) => ({ key: String(index), label: index ? "终点" : "起点", coordinate }));
    const routePoints = routeTileMap ? tilePoints(routePointData, routeTileMap) : mapPoints(routePointData);
    return {
      kind: "route", title: "路线规划", badge: plans.length > 1 ? `${plans.length} 个方案` : labels[text(plans[0]?.mode) ?? ""], icon: IconRoute,
      meta: [], items: [], placeName: "", address: "", coordinate: "", origin: first(from.name) || "起点", destination: first(to.name) || "终点",
      stats: plans.map(plan => ({ label: [labels[text(plan.mode) ?? ""], plan.distance !== undefined && formatDistance(plan.distance)].filter(Boolean).join(" · "), value: formatDuration(plan.duration) || "—" })),
      steps: [], weatherCurrent: "", weatherPlace: "", weatherItems: [], mapPoints: [], mapCoordinates: [], routeCoordinates, routePoints, routePath: routePath(routePoints), carouselLabel: "", carouselItems: [], tileMap: routeTileMap,
    };
  }
  if (name.includes("direction_") || name.includes("distance") || details.toolName?.toString().includes("direction_")) {
    const route = record(source.route) ?? source;
    const paths = list(route.paths ?? route.transits ?? source.paths);
    const firstPath = record(paths[0]) ?? route;
    const steps = list(firstPath.steps ?? route.steps).map(item => { const row = record(item); return first(row?.instruction, row?.road, row?.name, item); }).filter(Boolean).slice(0, 6);
    const originPair = coordinatePair(route.origin ?? source.origin ?? props.tool.args?.origin);
    const destinationPair = coordinatePair(route.destination ?? source.destination ?? props.tool.args?.destination);
    const polyline = first(firstPath.polyline, route.polyline);
    const polylinePoints = polyline.split(/[;|]/).map(coordinatePair).filter((point): point is [number, number] => Boolean(point));
    const routeCoordinates = polylinePoints.length >= 2 ? polylinePoints : [originPair, destinationPair].filter((point): point is [number, number] => Boolean(point));
    const routeTileMap = tileMap(routeCoordinates);
    const routePointData = routeCoordinates.map((coordinate, index) => ({ key: String(index), label: index === 0 ? "起点" : index === routeCoordinates.length - 1 ? "终点" : "", coordinate }));
    const routePoints = routeTileMap ? tilePoints(routePointData, routeTileMap) : mapPoints(routePointData);
    return {
      kind: "route", title: "路线规划", badge: name.includes("transit") ? "公共交通" : name.includes("walking") ? "步行" : name.includes("bicycling") ? "骑行" : "驾车", icon: IconRoute,
      meta: [], items: [], placeName: "", address: "", coordinate: "", origin: first(route.origin, source.origin, props.tool.args?.origin) || "起点", destination: first(route.destination, source.destination, props.tool.args?.destination) || "终点",
      stats: [{ label: "距离", value: formatDistance(firstPath.distance ?? route.distance) || "—" }, { label: "预计用时", value: formatDuration(firstPath.duration ?? route.duration) || "—" }, ...(text(firstPath.tolls) ? [{ label: "费用", value: `${firstPath.tolls} 元` }] : [])], steps, weatherCurrent: "", weatherPlace: "", weatherItems: [], mapPoints: [], mapCoordinates: [], routeCoordinates, routePoints, routePath: routePath(routePoints), carouselLabel: "", carouselItems: [], tileMap: routeTileMap,
    };
  }
  const resultRows = list(source.pois ?? source.results ?? source.data);
  const detailRow = record(source.poi) ?? (source.name || source.formatted_address || source.location ? source : undefined);
  const pois = (resultRows.length ? resultRows : detailRow ? [detailRow] : []).map((item, index) => {
    const row = record(item) ?? {};
    const pair = coordinatePair(row.location ?? row.coordinate ?? row);
    return { key: first(row.id, index) || String(index), index: index + 1, name: first(row.name, row.title, row.address) || "地点", address: first(row.address, row.formatted_address, row.pname && `${row.pname}${text(row.city) ?? ""}`), detail: first(row.type, row.tel, row.business_area, row.category), ...(pair ? { lng: pair[0], lat: pair[1] } : {}), photos: photos(row) };
  }).slice(0, 8);
  const item = record(pois[0]);
  const location = record(source.location);
  const centerPair = [coordinatePair(source.location), coordinatePair(source.longitude && source.latitude ? `${source.longitude},${source.latitude}` : undefined), coordinatePair(props.tool.args?.location), findCoordinate(source), findCoordinate(raw)].find(isCoordinatePair);
  const coordinate = first(source.location, source.longitude && source.latitude ? `${source.longitude},${source.latitude}` : undefined, props.tool.args?.location, centerPair?.join(","));
  const independentPointData = pois.map(poi => ({ key: poi.key, label: poi.name, coordinate: poi.lng !== undefined && poi.lat !== undefined ? [poi.lng, poi.lat] as Coordinate : undefined })).filter((point): point is { key: string; label: string; coordinate: Coordinate } => isCoordinatePair(point.coordinate));
  const mapCoordinateData = independentPointData.length ? independentPointData : centerPair ? [{ key: "center", label: first(pois[0]?.name, "搜索中心"), coordinate: centerPair }] : [];
  const placeTileMap = tileMap(mapCoordinateData.map(point => point.coordinate));
  const placePoints = placeTileMap ? tilePoints(mapCoordinateData, placeTileMap) : mapPoints(mapCoordinateData);
  const fallbackPoints = placePoints.length ? placePoints : pois.map((poi, index) => ({
    key: poi.key,
    label: poi.name,
    x: 16 + (index % 4) * 23,
    y: 18 + Math.floor(index / 4) * 28,
  }));
  const photoCarousel = pois.flatMap(poi => poi.photos.map((url, index) => ({ key: `${poi.key}-${index}`, placeKey: poi.key, name: poi.name, address: poi.address ?? "", detail: poi.detail, url }))).slice(0, 12);
  const placeCarousel = photoCarousel.length ? photoCarousel : pois.map(poi => ({ key: poi.key, placeKey: poi.key, name: poi.name, address: poi.address ?? "", detail: poi.detail }));
  return {
    kind: "place", title: pois.length > 1 ? "地点推荐" : name.includes("geocode") ? "地址解析" : "地点详情", badge: pois.length ? `${pois.length} 个结果` : "已定位", icon: name.includes("search") ? IconSearch : IconMapPin,
    placeName: first(source.name, source.formatted_address, item?.name), address: first(source.formatted_address, source.address, item?.address), coordinate: location ? first(location.lng && location.lat ? `${location.lng},${location.lat}` : location) : coordinate,
    meta: [first(source.city, source.adcode), first(source.type, source.category)].filter(Boolean), items: pois, origin: "", destination: "", stats: [], steps: [], weatherCurrent: "", weatherPlace: "", weatherItems: [], mapPoints: placeTileMap ? placePoints : fallbackPoints, mapCoordinates: mapCoordinateData, routeCoordinates: [], routePoints: [], routePath: "", tileMap: placeTileMap, carouselLabel: photoCarousel.length ? "店铺图片" : "地点", carouselItems: placeCarousel,
  };
});

const selectedPlace = computed(() => view.value.items.find(item => item.key === activePlaceKey.value) ?? view.value.items[0]);
const interactivePlaceCoordinates = computed(() => {
  const merged = new Map(view.value.mapCoordinates.map(point => [point.key, point] as const));
  for (const point of geocodedPlaceCoordinates.value) merged.set(point.key, point);
  return [...merged.values()];
});

function selectPlace(key: string) {
  activePlaceKey.value = key;
  const item = view.value.items.find(place => place.key === key);
  if (!item || (item.lng !== undefined && item.lat !== undefined)) return;
  const address = [item.name, item.address].filter(Boolean).join(" ");
  if (!address) return;
  void geocodePlace(key, item.name, address);
}

async function geocodePlace(key: string, label: string, address: string) {
  try {
    const api = await loadAmap();
    if (!api.Geocoder) return;
    const geocoder = new api.Geocoder();
    geocoder.getLocation(address, (_status, result) => {
      const coordinate = findCoordinate(result);
      if (!coordinate || !isCoordinatePair(coordinate)) return;
      geocodedPlaceCoordinates.value = [
        ...geocodedPlaceCoordinates.value.filter(point => point.key !== key),
        { key, label, coordinate },
      ];
    });
  } catch {
    // 地图 SDK 失败时保留店铺卡片，避免影响会话滚动和其他工具结果。
  }
}

function selectRouteMarker(key: string) {
  activeRouteMarker.value = key;
}

function scrollRail(rail: HTMLElement | undefined, direction: number) {
  rail?.scrollBy({ left: direction * Math.max(rail.clientWidth * 0.78, 180), behavior: "smooth" });
}

function onRailWheel(event: WheelEvent) {
  const rail = event.currentTarget as HTMLElement | null;
  if (!isLinux) {
    if (!rail || rail.scrollWidth <= rail.clientWidth) return;
    const canMove = event.deltaY < 0 ? rail.scrollLeft > 0 : rail.scrollLeft + rail.clientWidth < rail.scrollWidth - 1;
    if (!canMove) return;
    event.preventDefault();
    rail.scrollBy({ left: event.deltaY || event.deltaX, behavior: "auto" });
    return;
  }
  if (!rail || event.ctrlKey || event.metaKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY) || rail.scrollWidth <= rail.clientWidth) return;
  const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 40 : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? rail.clientWidth : 1;
  const delta = event.deltaY * unit;
  const canMove = delta < 0 ? rail.scrollLeft > 0 : rail.scrollLeft + rail.clientWidth < rail.scrollWidth - 1;
  if (!canMove) return;
  event.preventDefault();
  rail.scrollBy({ left: delta, behavior: "auto" });
}
</script>

<style scoped lang="scss">
.amapCard { margin: var(--uiSpace6) 0; overflow: hidden; border: 1px solid color-mix(in srgb, var(--uiBorderSubtle) 80%, transparent); border-radius: 20px; background: var(--uiFillDefault); color: var(--uiTextPrimary); box-shadow: 0 10px 30px rgba(23, 53, 74, .08); }
.amapHeader { display: flex; align-items: center; gap: 10px; padding: 12px 14px; background: linear-gradient(120deg, color-mix(in srgb, var(--uiAccentTint) 42%, var(--uiFillDefault)), var(--uiFillDefault) 72%); }
.amapIcon { display: grid; flex: 0 0 34px; width: 34px; height: 34px; place-items: center; border-radius: 12px; background: var(--uiAccentTint); color: var(--uiAccentText); }
h3 { min-width: 0; flex: 1; margin: 0; font-size: var(--uiFontBody); font-weight: 680; }
.amapBadge { padding: 4px 9px; border-radius: 999px; background: color-mix(in srgb, var(--uiFillSubtle) 72%, transparent); color: var(--uiTextSecondary); font-size: var(--uiFontCaption); white-space: nowrap; }
.amapBody { display: grid; gap: 12px; padding: 0 12px 14px; }
.mapShell { height: clamp(220px, 34vw, 390px); overflow: hidden; border-radius: 16px; background: #dce7ef; box-shadow: inset 0 0 0 1px rgba(255, 255, 255, .5); }
.mapShell > * { width: 100%; height: 100%; }
.mapFallback { display: grid; height: 100%; place-items: center; color: #6a858d; background: linear-gradient(135deg, #e9f2f4, #d9e9ee); }
.placeFocus { display: flex; align-items: center; gap: 10px; min-width: 0; padding: 0 3px; }
.focusIndex { display: grid; flex: 0 0 28px; width: 28px; height: 28px; place-items: center; border-radius: 10px; background: var(--uiAccentTint); color: var(--uiAccentText); font-size: var(--uiFontCaption); font-weight: 700; }
.placeFocus > div { display: grid; min-width: 0; gap: 2px; }.placeFocus strong { overflow: hidden; font-size: var(--uiFontLabel); text-overflow: ellipsis; white-space: nowrap; }.placeFocus span { overflow: hidden; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); text-overflow: ellipsis; white-space: nowrap; }
.railSection { display: grid; gap: 7px; min-width: 0; }.railHeader { display: flex; align-items: center; justify-content: space-between; gap: 8px; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }.railButtons { display: flex; gap: 4px; }.railButtons button { display: grid; width: 25px; height: 25px; padding: 0; place-items: center; border: 1px solid var(--uiBorderSubtle); border-radius: 8px; background: var(--uiFillDefault); color: var(--uiTextSecondary); font-size: 18px; line-height: 1; cursor: pointer; }.railButtons button:hover { color: var(--uiAccentText); border-color: var(--uiAccentText); }
.contentRail { display: flex; gap: 9px; min-width: 0; overflow-x: auto; padding: 2px 2px 6px; scroll-behavior: smooth; scroll-snap-type: x mandatory; overscroll-behavior-inline: contain; scrollbar-width: none; touch-action: pan-x; }.contentRail::-webkit-scrollbar { display: none; }
.railCard { display: grid; flex: 0 0 min(214px, 68vw); gap: 8px; padding: 0 0 10px; overflow: hidden; text-align: left; border: 1px solid var(--uiBorderSubtle); border-radius: 14px; background: var(--uiFillDefault); color: var(--uiTextPrimary); box-shadow: 0 3px 12px rgba(23, 53, 74, .05); scroll-snap-align: start; cursor: pointer; }.railCard:hover, .railCard.selected { border-color: color-mix(in srgb, var(--uiAccentText) 65%, var(--uiBorderSubtle)); box-shadow: 0 5px 16px rgba(40, 120, 240, .14); }.railImage { display: grid; height: 116px; place-items: center; overflow: hidden; background: var(--uiFillSubtle); color: var(--uiTextTertiary); }.railImage img { display: block; width: 100%; height: 100%; object-fit: cover; }.railCopy { display: grid; gap: 3px; min-width: 0; padding: 0 10px; }.railCopy strong, .railCopy span, .railCopy small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }.railCopy strong { font-size: var(--uiFontLabel); }.railCopy span, .railCopy small { color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }.railCopy small { color: var(--uiTextTertiary); }
.routeSummary { display: flex; align-items: center; gap: 8px; min-width: 0; padding: 0 3px; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }.routeEndpoint { display: flex; align-items: center; min-width: 0; gap: 6px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }.routeEndpoint.selected { color: var(--uiTextPrimary); font-weight: 650; }.routeArrow { flex: 0 0 auto; color: var(--uiTextTertiary); }.endpointDot { flex: 0 0 8px; width: 8px; height: 8px; border-radius: 50%; background: var(--uiAccentText); }.endpointDot.destination { background: var(--uiDangerText); }.endpointDot.origin { background: #20a875; }
.routeStats { display: flex; gap: 7px; min-width: 0; overflow-x: auto; scrollbar-width: none; }.routeStats::-webkit-scrollbar { display: none; }.statPill { display: grid; flex: 0 0 auto; gap: 2px; padding: 8px 11px; border-radius: 11px; background: var(--uiFillSubtle); }.statPill strong { font-size: var(--uiFontLabel); }.statPill span { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.stepCard { display: grid; flex: 0 0 min(236px, 72vw); gap: 7px; min-height: 74px; padding: 10px; border: 1px solid var(--uiBorderSubtle); border-radius: 13px; background: var(--uiFillSubtle); scroll-snap-align: start; }.stepCard span { color: var(--uiAccentText); font-size: var(--uiFontCaption); font-weight: 700; }.stepCard strong { color: var(--uiTextSecondary); font-size: var(--uiFontCaption); font-weight: 500; line-height: 1.45; }.weatherCurrent { display: flex; align-items: baseline; justify-content: space-between; gap: 8px; padding: 6px 3px 0; }.weatherCurrent strong { font-size: var(--uiFontTitle); }.weatherCurrent span { overflow: hidden; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); text-overflow: ellipsis; white-space: nowrap; }.weatherRail { padding-top: 0; }.weatherCard { flex-basis: 112px; min-height: 84px; }.weatherCard small { color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
@media (max-width: 520px) { .amapCard { border-radius: 16px; }.mapShell { min-height: 200px; }.railCard { flex-basis: 78vw; } }
</style>
