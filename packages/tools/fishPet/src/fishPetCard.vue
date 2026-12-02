<template>
  <el-card class="fishPetCard" shadow="never" @keydown.stop @keyup.stop>
    <div class="petHeader">
      <div class="petTitleGroup">
        <span class="petName">{{ petName }}</span>
        <el-tag size="small" type="primary" effect="dark" class="levelBadge">Lv.{{ level }}</el-tag>
        <el-tag size="small" :type="moodTagType" class="moodBadge">{{ moodLabel }}</el-tag>
      </div>
      <span class="streakInfo">连续陪伴 {{ streakDays }} 天</span>
    </div>

    <div class="petStageRow">
      <div class="fishAvatarBox" :class="moodClass">
        <svg class="fishIllustration" viewBox="0 0 220 150" xmlns="http://www.w3.org/2000/svg" aria-label="大肥鱼桌面伴侣">
          <circle class="waterBubble bubbleOne" cx="32" cy="44" r="5" />
          <circle class="waterBubble bubbleTwo" cx="20" cy="26" r="7.5" />
          <circle v-if="mood === 'thinking' || mood === 'excited'" class="waterBubble bubbleThree" cx="44" cy="20" r="4" />
          <path class="fishTail" d="M 160 76 C 188 44, 208 42, 204 76 C 208 110, 188 108, 160 76 Z" />
          <path class="fishDorsal" d="M 94 32 C 110 10, 136 16, 132 38 Z" />
          <ellipse class="fishBody" cx="104" cy="78" rx="66" ry="46" />
          <path class="fishBelly" d="M 48 84 C 66 120, 138 120, 156 86 C 134 102, 72 102, 48 84 Z" />
          <circle class="fishEyeWhite" cx="72" cy="66" r="10" />
          <circle v-if="mood !== 'sleeping'" class="fishEyePupil" :cx="pupilX" :cy="pupilY" r="5.5" />
          <path v-else class="fishEyeClosed" d="M 63 66 Q 72 73 81 66" />
          <circle v-if="mood !== 'sleeping'" class="fishEyeSparkle" cx="68" cy="63" r="2.2" />
          <ellipse class="fishCheek" cx="57" cy="80" rx="7" ry="4" />
          <path class="fishMouth" :d="mouthPath" />
          <path class="fishPectoral" d="M 102 86 C 116 98, 126 106, 108 112 C 96 106, 96 94, 102 86 Z" />
        </svg>
      </div>

      <div class="petContentCol">
        <div class="bubbleBox">
          <p class="bubbleText">{{ bubbleText }}</p>
        </div>
        <div class="activityBar">
          <span class="activityDot" />
          <span class="activityText">{{ currentActivity }}</span>
        </div>
      </div>
    </div>

    <div class="petMetrics">
      <div class="metricItem satietyBar">
        <span class="metricName">饱食度</span>
        <div class="metricProgress">
          <el-progress :percentage="satiety" :strokeWidth="8" :showText="false" status="warning" />
        </div>
        <span class="metricValue">{{ satiety }}%</span>
      </div>
      <div class="metricItem happinessBar">
        <span class="metricName">心情值</span>
        <div class="metricProgress">
          <el-progress :percentage="happiness" :strokeWidth="8" :showText="false" status="success" />
        </div>
        <span class="metricValue">{{ happiness }}%</span>
      </div>
      <div class="metricItem energyBar">
        <span class="metricName">精力值</span>
        <div class="metricProgress">
          <el-progress :percentage="energy" :strokeWidth="8" :showText="false" />
        </div>
        <span class="metricValue">{{ energy }}%</span>
      </div>
    </div>

    <div class="petFooter">
      <span class="tokensFedStat">累计投喂：<strong>{{ tokensFed }}</strong> Tokens</span>
      <span class="xpStat">经验值：{{ xp }} / {{ nextLevelXp }} XP</span>
      <a
        v-if="overlayUrl"
        class="overlayLink"
        :href="overlayUrl"
        target="_blank"
        rel="noopener noreferrer">
        打开本地伴侣小窗
      </a>
    </div>
  </el-card>
</template>

<script setup lang="ts">
import { computed } from "vue";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/card/style/css";
import "element-plus/es/components/tag/style/css";
import "element-plus/es/components/progress/style/css";
import type { ToolCall } from "@coda/tools-scaffold/runtime";
import type { FishPetActionResult, FishPetMood, FishPetState } from "./fishPetTypes";

const props = defineProps<{ tool: ToolCall; directory?: string; toolSessionId?: string }>();

const moodLabelMap: Record<FishPetMood, string> = {
  idle: "悠闲待机",
  thinking: "认真思考",
  reading: "潜泳查阅",
  writing: "挥鳍编码",
  executing: "执行验证",
  eating: "大口干饭",
  sleeping: "呼呼补觉",
  excited: "开心摇尾",
  confused: "肚饿迷糊",
};

const parsedResult = computed<FishPetActionResult | undefined>(() => {
  if (!props.tool.result) return undefined;
  try {
    const raw = JSON.parse(props.tool.result) as FishPetActionResult & { state?: FishPetState };
    return raw && typeof raw === "object" ? raw : undefined;
  } catch {
    return undefined;
  }
});

const petState = computed<Partial<FishPetState>>(() => {
  if (parsedResult.value?.state) return parsedResult.value.state;
  const args = props.tool.args ?? {};
  return {
    petName: typeof args.petName === "string" ? args.petName : "大肥鱼",
    mood: typeof args.mood === "string" ? (args.mood as FishPetMood) : "idle",
    bubbleText: typeof args.bubbleText === "string"
      ? args.bubbleText
      : "咕噜咕噜~ 大肥鱼正在响应你的召唤！",
    currentActivity: typeof args.taskDetail === "string"
      ? args.taskDetail
      : typeof args.action === "string"
        ? `执行操作：${args.action}`
        : "水面待机中",
  };
});

const petName = computed(() => petState.value.petName || "大肥鱼");
const mood = computed<FishPetMood>(() => petState.value.mood || "idle");
const moodLabel = computed(() => moodLabelMap[mood.value] || "待机中");
const moodClass = computed(() => ({
  moodExcited: mood.value === "excited" || mood.value === "eating",
  moodSleeping: mood.value === "sleeping",
  moodWorking: mood.value === "thinking" || mood.value === "reading" || mood.value === "writing" || mood.value === "executing",
  moodConfused: mood.value === "confused",
}));

const moodTagType = computed<"success" | "warning" | "info" | "primary" | "danger">(() => {
  if (mood.value === "excited" || mood.value === "eating") return "success";
  if (mood.value === "confused") return "warning";
  if (mood.value === "sleeping") return "info";
  return "primary";
});

const level = computed(() => petState.value.level ?? 1);
const xp = computed(() => petState.value.xp ?? 0);
const nextLevelXp = computed(() => petState.value.nextLevelXp ?? 100);
const streakDays = computed(() => petState.value.streakDays ?? 1);
const satiety = computed(() => Math.min(100, Math.max(0, petState.value.satiety ?? 82)));
const happiness = computed(() => Math.min(100, Math.max(0, petState.value.happiness ?? 86)));
const energy = computed(() => Math.min(100, Math.max(0, petState.value.energy ?? 90)));
const tokensFed = computed(() => petState.value.tokensFed ?? 0);
const bubbleText = computed(() => petState.value.bubbleText || parsedResult.value?.summary || "咕噜咕噜~ 大肥鱼陪你一起推进任务！");
const currentActivity = computed(() => petState.value.currentActivity || "水面待机中");
const overlayUrl = computed(() => petState.value.overlayUrl || "");

const pupilX = computed(() => {
  if (mood.value === "reading" || mood.value === "writing") return 67;
  if (mood.value === "thinking") return 71;
  return 70;
});

const pupilY = computed(() => {
  if (mood.value === "thinking") return 62;
  if (mood.value === "reading") return 68;
  return 66;
});

const mouthPath = computed(() => {
  if (mood.value === "eating" || mood.value === "excited") {
    return "M 47 76 Q 55 89 63 76 Z";
  }
  if (mood.value === "confused") {
    return "M 49 82 Q 55 76 61 82";
  }
  if (mood.value === "sleeping") {
    return "M 51 80 Q 55 81 59 80";
  }
  return "M 48 78 Q 55 85 62 78";
});
</script>

<style scoped lang="scss">
.fishPetCard {
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

  .petHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    margin-bottom: var(--uiSpace12);

    .petTitleGroup {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace6);

      .petName {
        font-size: var(--uiFontProse);
        font-weight: 700;
        color: var(--uiTextPrimary);
      }
    }

    .streakInfo {
      font-size: var(--uiFontLabel);
      color: var(--uiTextSecondary);
      flex-shrink: 0;
      font-variant-numeric: tabular-nums;
    }
  }

  .petStageRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    margin-bottom: var(--uiSpace12);

    .fishAvatarBox {
      width: 128px;
      height: 92px;
      flex-shrink: 0;
      display: flex;
      align-items: center;
      justify-content: center;
      background: var(--uiFillSubtle);
      border-radius: var(--uiRadiusSm);

      .fishIllustration {
        width: 118px;
        height: 82px;
        transition: transform var(--uiDurationSlow) var(--uiEaseStandard);

        .waterBubble {
          fill: var(--uiNode7Mid);
          opacity: 0.45;
        }

        .fishTail {
          fill: var(--uiBrand);
        }

        .fishDorsal {
          fill: color-mix(in oklch, var(--uiBrand) 76%, var(--uiBgSurface));
        }

        .fishBody {
          fill: var(--uiBrand);
        }

        .fishBelly {
          fill: var(--uiBgFixedWhite);
          opacity: 0.92;
        }

        .fishEyeWhite {
          fill: var(--uiBgFixedWhite);
        }

        .fishEyePupil {
          fill: var(--uiOnNodeSolid);
        }

        .fishEyeClosed {
          stroke: var(--uiOnNodeSolid);
          stroke-width: 2.5;
          fill: none;
          stroke-linecap: round;
        }

        .fishEyeSparkle {
          fill: var(--uiBgFixedWhite);
        }

        .fishCheek {
          fill: var(--uiNode11Mid);
          opacity: 0.65;
        }

        .fishMouth {
          stroke: var(--uiOnNodeSolid);
          stroke-width: 2.4;
          fill: none;
          stroke-linecap: round;
        }

        .fishPectoral {
          fill: color-mix(in oklch, var(--uiBrand) 76%, var(--uiBgSurface));
        }
      }

      &.moodExcited .fishIllustration {
        transform: translateY(-3px) scale(1.04);
      }

      &.moodSleeping .fishIllustration {
        opacity: 0.85;
      }
    }

    .petContentCol {
      flex: 1;
      min-width: 0;
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);

      .bubbleBox {
        background: var(--uiFillSubtle);
        border-radius: var(--uiRadiusSm);
        padding: var(--uiSpace8) var(--uiSpace12);

        .bubbleText {
          margin: 0;
          font-size: var(--uiFontBodySm);
          line-height: 1.5;
          color: var(--uiTextPrimary);
          white-space: pre-wrap;
          overflow-wrap: anywhere;
        }
      }

      .activityBar {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        font-size: var(--uiFontLabel);
        color: var(--uiTextSecondary);

        .activityDot {
          width: 7px;
          height: 7px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiSuccessIcon);
          flex-shrink: 0;
        }

        .activityText {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }
    }
  }

  .petMetrics {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    padding: var(--uiSpace10) var(--uiSpace12);
    background: var(--uiFillSubtle);
    border-radius: var(--uiRadiusSm);
    margin-bottom: var(--uiSpace10);

    .metricItem {
      display: flex;
      align-items: center;
      gap: var(--uiSpace10);
      font-size: var(--uiFontLabel);

      .metricName {
        width: 44px;
        color: var(--uiTextSecondary);
        flex-shrink: 0;
      }

      .metricProgress {
        flex: 1;
        min-width: 0;
      }

      .metricValue {
        width: 36px;
        text-align: right;
        color: var(--uiTextPrimary);
        font-variant-numeric: tabular-nums;
        flex-shrink: 0;
      }
    }
  }

  .petFooter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    font-size: var(--uiFontLabel);
    color: var(--uiTextSecondary);

    .tokensFedStat strong {
      color: var(--uiBrandText);
    }

    .overlayLink {
      color: var(--uiBrandText);
      text-decoration: none;
      font-weight: 600;
      border-radius: var(--uiRadiusSm);

      &:hover {
        text-decoration: underline;
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
      }
    }
  }
}
</style>
