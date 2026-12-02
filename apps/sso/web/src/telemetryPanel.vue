<template>
  <section class="panelCard telemetryPanel" aria-labelledby="sectionMainHeading" :aria-busy="loading">
    <header class="panelHeader">
      <div>
        <h2 id="sectionMainHeading" tabindex="-1">使用统计</h2>
        <p class="mutedText">
          匿名使用统计，按北京时间切日；客户端每分钟上报一次，页面每 30 秒自动刷新。
          <template v-if="updatedAt">更新于 {{ updatedAt }}</template>
        </p>
      </div>
      <div class="rangeSwitch" role="group" aria-label="统计范围">
        <button
          v-for="option in rangeOptions"
          :key="option"
          type="button"
          :class="{ activeRange: days === option }"
          :aria-pressed="days === option"
          :disabled="loading && days === option"
          @click="changeDays(option)"
        >
          {{ option }} 天
        </button>
      </div>
    </header>

    <p v-if="errorMessage" class="inlineNotice dangerNotice" role="alert">{{ errorMessage }}</p>

    <p v-if="notConfigured" class="inlineNotice" role="status">
      统计服务未配置：SSO 需要同时设置 <code>CODA_TELEMETRY_ORIGIN</code> 与 <code>CODA_TELEMETRY_STATS_SECRET</code>。
    </p>

    <p v-else-if="!stats" class="mutedText">{{ loading ? "正在加载统计数据…" : "暂无数据" }}</p>

    <template v-else>
      <section class="statGroup" aria-labelledby="liveHeading">
        <h3 id="liveHeading">实时</h3>
        <div class="tileGrid">
          <div class="statTile liveTile">
            <span class="tileLabel"><span class="liveDot" aria-hidden="true" />当前在线</span>
            <strong>{{ format(stats.live.users) }}</strong>
            <span class="tileHint">最近 {{ stats.live.windowSeconds / 60 }} 分钟有上报 · {{ format(stats.live.sessions) }} 个会话</span>
          </div>
          <div v-for="tile in todayTiles" :key="tile.label" class="statTile">
            <span class="tileLabel">{{ tile.label }}</span>
            <strong>{{ tile.value }}</strong>
            <span class="tileHint">昨日 {{ tile.previous }}</span>
          </div>
        </div>
      </section>

      <section class="statGroup" aria-labelledby="trendHeading">
        <h3 id="trendHeading">趋势</h3>
        <trendChart title="每日活跃" :labels="labels" :series="activitySeries" />
        <trendChart title="人均活跃时长" :labels="labels" :series="activeMinutesSeries" unit="minutes" />
      </section>

      <section class="statGroup" aria-labelledby="retentionHeading">
        <h3 id="retentionHeading">留存</h3>
        <div class="tileGrid">
          <div v-for="tile in retentionTiles" :key="tile.label" class="statTile">
            <span class="tileLabel">{{ tile.label }}</span>
            <strong>{{ tile.value }}</strong>
            <span class="tileHint">{{ tile.hint }}</span>
          </div>
        </div>
        <trendChart title="每日新用户次日留存率" :labels="labels" :series="retentionSeries" unit="percent" />
      </section>

      <section class="statGroup" aria-labelledby="distributionHeading">
        <h3 id="distributionHeading">分布 <span class="headingHint">（按用户数，{{ stats.days }} 天内）</span></h3>
        <div class="listGrid">
          <barList title="客户端" :items="bucketItems('client', clientLabels)" />
          <barList title="版本" :items="bucketItems('appVersion')" />
          <barList title="系统" :items="bucketItems('platform')" />
          <barList title="语言" :items="bucketItems('language')" />
        </div>
      </section>

      <section class="statGroup" aria-labelledby="featureHeading">
        <h3 id="featureHeading">功能使用 <span class="headingHint">（{{ stats.days }} 天内）</span></h3>
        <div class="tileGrid">
          <div v-for="tile in featureTiles" :key="tile.label" class="statTile">
            <span class="tileLabel">{{ tile.label }}</span>
            <strong>{{ tile.value }}</strong>
            <span class="tileHint">{{ tile.hint }}</span>
          </div>
        </div>
        <div class="listGrid">
          <barList title="打开次数" :items="eventItems" />
          <barList title="节点类型（每人最近一块画布）" :items="nodeTypeItems" />
        </div>
      </section>

      <section class="statGroup" aria-labelledby="agentHeading">
        <h3 id="agentHeading">Agent <span class="headingHint">（{{ stats.days }} 天内）</span></h3>
        <div class="agentGrid">
          <article v-for="card in agentCards" :key="card.key" class="agentCard" :aria-labelledby="`agent${card.key}`">
            <header>
              <h4 :id="`agent${card.key}`">{{ card.label }}</h4>
              <span class="mutedText">发送 {{ format(card.started) }} 次</span>
            </header>
            <dl class="agentNumbers">
              <div><dt>成功率</dt><dd>{{ card.successRate }}</dd></div>
              <div><dt>成功平均耗时</dt><dd>{{ card.averageSeconds }}</dd></div>
              <div><dt>进行中或未回报</dt><dd>{{ format(card.pending) }}</dd></div>
            </dl>
            <div v-if="card.finished" class="outcomeBar" aria-hidden="true">
              <span v-for="part in card.parts" v-show="part.count" :key="part.key" :class="['outcomePart', part.key]" :style="{ flexGrow: part.count }" />
            </div>
            <ul class="outcomeLegend">
              <li v-for="part in card.parts" :key="part.key">
                <span :class="['outcomeSwatch', part.key]" aria-hidden="true" />
                {{ part.label }} <strong>{{ format(part.count) }}</strong>
              </li>
            </ul>
          </article>
        </div>
        <trendChart title="每日 Agent 发送次数" :labels="labels" :series="agentSeries" />
      </section>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { ssoAdminApi } from "./adminApi";
import type { SsoAdminTelemetryAgent, SsoAdminTelemetryDays, SsoAdminTelemetryStats } from "./adminApi";
import trendChart from "./trendChart.vue";
import type { TrendSeries } from "./trendChart.vue";
import barList from "./barList.vue";
import type { BarItem } from "./barList.vue";

const refreshMs = 30_000;
const rangeOptions: SsoAdminTelemetryDays[] = [7, 30, 90];
const clientLabels: Record<string, string> = { desktop: "桌面", mobile: "手机", web: "网页", relay: "网页接力", browser: "浏览器" };
const eventLabels: Record<string, string> = {
  "page.coda": "打开 Coda",
  "page.home": "打开首页",
  "page.workspace": "打开工作台",
  "workspace.canvas": "切到画布",
  "workspace.document": "切到文档",
};
const nodeLabels: Record<string, string> = {
  textNode: "文本", imageNode: "图片", videoNode: "视频", audioNode: "音频",
  imageGenerationNode: "图片生成", videoGenerationNode: "视频生成", audioGenerationNode: "音频生成",
  director3dNode: "3D 导演", canvasGroup: "分组", other: "其他",
};

const days = ref<SsoAdminTelemetryDays>(30);
const stats = ref<SsoAdminTelemetryStats | null>(null);
const notConfigured = ref(false);
const loading = ref(false);
const errorMessage = ref("");
const updatedAt = ref("");
let controller: AbortController | undefined;
let timer: number | undefined;

const format = (value: number) => value.toLocaleString("zh-CN");
const percent = (part: number, whole: number) => (whole > 0 ? `${((part / whole) * 100).toFixed(1)}%` : "—");

async function refresh() {
  controller?.abort();
  const current = new AbortController();
  controller = current;
  loading.value = true;
  try {
    const result = await ssoAdminApi.telemetry(days.value, current.signal);
    if (controller !== current) return;
    notConfigured.value = !result.configured;
    stats.value = result.configured ? result : null;
    errorMessage.value = "";
    updatedAt.value = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  } catch (error) {
    if (current.signal.aborted) return;
    // 刷新失败时保留上一次的数据，只提示错误。
    errorMessage.value = error instanceof Error ? error.message : "加载统计数据失败";
  } finally {
    if (controller === current) loading.value = false;
  }
}

function changeDays(option: SsoAdminTelemetryDays) {
  if (days.value === option) return;
  days.value = option;
  void refresh();
}

// 页面在后台时不轮询，切回前台立即刷新一次。
function handleVisibility() {
  if (document.visibilityState === "visible") void refresh();
}

onMounted(() => {
  void refresh();
  timer = window.setInterval(() => {
    if (document.visibilityState === "visible") void refresh();
  }, refreshMs);
  document.addEventListener("visibilitychange", handleVisibility);
});

onBeforeUnmount(() => {
  window.clearInterval(timer);
  document.removeEventListener("visibilitychange", handleVisibility);
  controller?.abort();
});

defineExpose({ refresh });

const series = computed(() => stats.value?.series ?? []);
const labels = computed(() => series.value.map(item => item.date));
const todayRow = computed(() => series.value.at(-1));
const yesterdayRow = computed(() => series.value.at(-2));
const minutesPerUser = (row?: { activeSeconds: number; users: number }) =>
  row && row.users > 0 ? row.activeSeconds / 60 / row.users : null;

const todayTiles = computed(() => {
  const today = todayRow.value;
  const yesterday = yesterdayRow.value;
  const minutes = (value: number | null) => (value === null ? "—" : `${value.toFixed(1)} 分钟`);
  return [
    { label: "今日活跃用户", value: format(today?.users ?? 0), previous: format(yesterday?.users ?? 0) },
    { label: "今日会话", value: format(today?.sessions ?? 0), previous: format(yesterday?.sessions ?? 0) },
    { label: "今日新用户", value: format(today?.newUsers ?? 0), previous: format(yesterday?.newUsers ?? 0) },
    { label: "今日人均活跃", value: minutes(minutesPerUser(today)), previous: minutes(minutesPerUser(yesterday)) },
  ];
});

const activitySeries = computed<TrendSeries[]>(() => [
  { key: "users", label: "活跃用户", color: "var(--vizSeries1)", values: series.value.map(item => item.users) },
  { key: "newUsers", label: "新用户", color: "var(--vizSeries2)", values: series.value.map(item => item.newUsers) },
  { key: "sessions", label: "会话", color: "var(--vizSeries3)", values: series.value.map(item => item.sessions) },
]);
const activeMinutesSeries = computed<TrendSeries[]>(() => [
  { key: "minutes", label: "人均活跃分钟", color: "var(--vizSeries1)", values: series.value.map(item => minutesPerUser(item)) },
]);
const retentionSeries = computed<TrendSeries[]>(() => [
  {
    key: "nextDay",
    label: "次日留存率",
    color: "var(--vizSeries1)",
    values: series.value.map(item => (item.retainedNextDay === null || item.newUsers === 0 ? null : (item.retainedNextDay / item.newUsers) * 100)),
  },
]);
const retentionTiles = computed(() => {
  const retention = stats.value?.retention;
  if (!retention) return [];
  return [
    { label: "次日留存", value: percent(retention.nextDay.retained, retention.nextDay.cohort), hint: `${format(retention.nextDay.retained)} / ${format(retention.nextDay.cohort)} 位新用户` },
    { label: "第 7 天留存", value: percent(retention.day7.retained, retention.day7.cohort), hint: `${format(retention.day7.retained)} / ${format(retention.day7.cohort)} 位新用户` },
  ];
});

function bucketItems(field: keyof SsoAdminTelemetryStats["distributions"], names: Record<string, string> = {}): BarItem[] {
  return (stats.value?.distributions[field] ?? []).map(item => ({
    key: item.key,
    label: names[item.key] ?? (item.key || "未知"),
    value: item.users,
    hint: `${format(item.sessions)} 会话`,
  }));
}

const featureTiles = computed(() => {
  const features = stats.value?.features;
  const canvas = stats.value?.canvas;
  if (!features || !canvas) return [];
  return [
    { label: "使用 Coda", value: format(features.codaUsers), hint: `占 ${percent(features.codaUsers, features.users)}` },
    { label: "使用 Work", value: format(features.workUsers), hint: `占 ${percent(features.workUsers, features.users)}` },
    { label: "画布平均节点", value: canvas.avgNodes.toFixed(1), hint: `${format(canvas.canvases)} 块画布` },
    { label: "画布平均连线", value: canvas.avgEdges.toFixed(1), hint: `${format(canvas.canvases)} 块画布` },
  ];
});
const eventItems = computed<BarItem[]>(() =>
  [...(stats.value?.features.events ?? [])]
    .sort((a, b) => b.total - a.total)
    .map(item => ({ key: item.key, label: eventLabels[item.key] ?? item.key, value: item.total, hint: `${format(item.users)} 人` })),
);
const nodeTypeItems = computed<BarItem[]>(() =>
  (stats.value?.canvas.nodeTypes ?? []).map(item => ({
    key: item.key, label: nodeLabels[item.key] ?? item.key, value: item.nodes, hint: `${format(item.canvases)} 块`,
  })),
);

function agentCard(key: "coda" | "work", label: string, agent: SsoAdminTelemetryAgent) {
  const finished = agent.success + agent.failed + agent.cancelled;
  return {
    key, label, finished,
    started: agent.started,
    pending: Math.max(0, agent.started - finished),
    successRate: percent(agent.success, finished),
    averageSeconds: agent.success > 0 ? `${(agent.durationMs.success / agent.success / 1000).toFixed(1)} 秒` : "—",
    parts: [
      { key: "success", label: "成功", count: agent.success },
      { key: "failed", label: "失败", count: agent.failed },
      { key: "cancelled", label: "取消", count: agent.cancelled },
    ],
  };
}
const agentCards = computed(() => {
  const agent = stats.value?.agent;
  return agent ? [agentCard("coda", "Coda", agent.coda), agentCard("work", "Work", agent.work)] : [];
});
const agentSeries = computed<TrendSeries[]>(() => [
  { key: "coda", label: "Coda", color: "var(--vizSeries1)", values: series.value.map(item => item.agentStarted.coda) },
  { key: "work", label: "Work", color: "var(--vizSeries2)", values: series.value.map(item => item.agentStarted.work) },
]);
</script>

<style lang="scss" scoped>
.telemetryPanel {
  min-width: 0;
}

.telemetryPanel {
  .panelHeader p {
    margin: 0;
  }

  .rangeSwitch {
    display: inline-flex;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    button {
      min-height: 32px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);

      &.activeRange {
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }
    }
  }

  .inlineNotice {
    margin: 0;
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusSm);
    background: var(--uiInfoTint);
    color: var(--uiInfoText);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    &.dangerNotice {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }
  }

  .statGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    padding-top: var(--uiSpace8);

    &:first-of-type {
      padding-top: 0;
    }

    h3 {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitleSm);
      line-height: var(--uiLineTitleSm);

      .headingHint {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        font-weight: 400;
      }
    }
  }

  .tileGrid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(130px, 100%), 1fr));
    gap: var(--uiSpace12);
  }

  .statTile {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .tileLabel {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }

    strong {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitle);
      line-height: var(--uiLineTitle);
      font-variant-numeric: tabular-nums;
    }

    .tileHint {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }
  }

  .liveTile {
    background: var(--uiSuccessTint);

    .liveDot {
      width: 8px;
      height: 8px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiSuccessIcon);
    }
  }

  .listGrid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: var(--uiSpace20) var(--uiSpace24);
  }

  .agentGrid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: var(--uiSpace12);
  }

  .agentCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    header {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: var(--uiSpace8);

      h4 {
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBody);
      }
    }
  }

  .agentNumbers {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--uiSpace8);
    margin: 0;

    div {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
    }

    dt {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }

    dd {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      font-weight: 600;
      font-variant-numeric: tabular-nums;
    }
  }

  .outcomeBar {
    display: flex;
    gap: 2px;
    height: 10px;

    .outcomePart {
      flex-basis: 0;
      min-width: 4px;
      border-radius: var(--uiRadiusFull);
    }
  }

  .outcomeLegend {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace4) var(--uiSpace16);
    margin: 0;
    padding: 0;
    list-style: none;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);

    li {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
    }

    strong {
      color: var(--uiTextPrimary);
      font-variant-numeric: tabular-nums;
    }
  }

  .outcomeSwatch {
    width: 8px;
    height: 8px;
    border-radius: var(--uiRadiusFull);
  }

  .success {
    background: var(--uiSuccessIcon);
  }

  .failed {
    background: var(--uiDangerIcon);
  }

  .cancelled {
    background: var(--uiFillStrong);
  }

  @media (max-width: 640px) {
    .agentNumbers {
      grid-template-columns: 1fr 1fr;
    }
  }
}
</style>
