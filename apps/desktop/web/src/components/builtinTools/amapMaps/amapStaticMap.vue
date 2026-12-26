<template>
  <div class="staticMap" :aria-label="ariaLabel">
    <div class="tileGrid" aria-hidden="true">
      <img v-for="tile in tileMap.tiles" :key="tile.key" :src="tile.url" alt="" loading="lazy" referrerpolicy="no-referrer" />
    </div>
    <svg class="tileOverlay" viewBox="0 0 100 66" role="img" :aria-label="ariaLabel">
      <path v-if="routePath" class="routeLine" :d="routePath" />
      <g v-for="point in points" :key="point.key" class="mapPin" :transform="`translate(${point.x} ${point.y})`">
        <circle :class="point.kind" r="3.1" />
        <text x="4.5" y="1.2">{{ point.label }}</text>
      </g>
      <g v-if="!points.length && routePoints.length">
        <circle class="routeOrigin" :cx="routePoints[0]?.x" :cy="routePoints[0]?.y" r="3.4" />
        <circle class="routeDestination" :cx="routePoints.at(-1)?.x" :cy="routePoints.at(-1)?.y" r="3.4" />
      </g>
    </svg>
    <span class="mapScale">高德</span>
  </div>
</template>

<script setup lang="ts">
type Tile = { key: string; url: string };
type Point = { key: string; label: string; x: number; y: number; kind?: string };

withDefaults(defineProps<{
  ariaLabel: string;
  tileMap: { tiles: Tile[] };
  points?: Point[];
  routePoints?: Point[];
  routePath?: string;
}>(), { points: () => [], routePoints: () => [], routePath: "" });
</script>

<style scoped lang="scss">
.staticMap { position: relative; height: 100%; overflow: hidden; background: #dce7ef; }
.tileGrid { display: grid; grid-template-columns: repeat(3, 1fr); width: 100%; height: 100%; }
.tileGrid img { display: block; width: 100%; height: 100%; min-width: 0; min-height: 0; object-fit: cover; }
.tileOverlay { position: absolute; inset: 0; display: block; width: 100%; height: 100%; pointer-events: none; }
.mapPin circle { fill: #2878f0; stroke: #fff; stroke-width: 1.2; }.mapPin circle.active { fill: #ef6a6a; }.mapPin text { fill: #1d3c45; font-size: 3.1px; font-weight: 650; paint-order: stroke; stroke: rgba(255,255,255,.82); stroke-width: .8px; }.mapScale { position: absolute; right: 9px; bottom: 8px; padding: 3px 7px; border-radius: 999px; background: rgba(255,255,255,.82); color: #42616a; font-size: 10px; -webkit-backdrop-filter: blur(8px); backdrop-filter: blur(8px); }
.routeLine { fill: none; stroke: #2878f0; stroke-width: 2.2; stroke-linecap: round; stroke-linejoin: round; filter: drop-shadow(0 1px 1px rgba(28,88,180,.32)); }.routeOrigin { fill: #20a875; stroke: #fff; stroke-width: 1.2; }.routeDestination { fill: #e85b62; stroke: #fff; stroke-width: 1.2; }
</style>
