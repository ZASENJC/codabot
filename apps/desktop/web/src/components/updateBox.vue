<template>
  <modalDialog
    v-model="visible"
    class="updateBox"
    width="520px"
    alignCenter
    destroyOnClose
    :showClose="false"
    :closeOnClickModal="false"
    @opened="emit('opened')"
    @close="emit('close')">
    <template #header="{ titleId, titleClass, close }">
      <span class="dialogBadge" data-tone="brand"><icon-sparkles /></span>
      <span :id="titleId" :class="titleClass" class="updateTitle">Coda Bot <span class="versionNumber">v{{ version }}</span> <statusTag tone="info" size="small" round>{{ stageLabel }}</statusTag></span>
      <span class="dialogSubtitle buildInfo"><span class="buildLabel">构建代码</span><code>{{ buildCode }}</code></span>
      <button class="closeButton" type="button" aria-label="关闭更新说明" @click="close">
        <icon-x :size="16" aria-hidden="true" />
      </button>
    </template>

    <div class="updateBody">
      <div class="artworkSection">
        <svg class="buildArtwork" viewBox="0 0 600 200" role="img" :aria-label="`构建 ${buildCode} 的色块图`">
          <g v-for="(tile, index) in buildTiles" :key="index" :transform="`translate(${index % 6 * 100} ${Math.floor(index / 6) * 100})`">
            <rect width="100" height="100" :fill="tile.background" />
            <g :transform="`rotate(${tile.rotation} 50 50)`" :fill="tile.foreground">
              <path v-if="tile.shape === 0" d="M0 0H100A100 100 0 0 1 0 100Z" />
              <circle v-else-if="tile.shape === 1" cx="50" cy="50" r="38" />
              <path v-else-if="tile.shape === 2" d="M0 0H50V50H100V100H50V50H0Z" />
              <path v-else d="M0 0H100V50H0Z" />
            </g>
          </g>
        </svg>
      </div>

      <section class="releaseSection" aria-label="更新内容">
        <h3 class="releaseTitle">更新内容</h3>
        <div class="releaseContent" tabindex="0" role="region" aria-label="Markdown 更新说明">
          <messageMarkdown v-if="markdown.trim()" :content="markdown" />
        </div>
      </section>
    </div>

    <template #footer>
      <actionButton class="confirmButton" variant="primary" size="medium" compactTouch @click="visible = false">开始使用<icon-arrow-right :size="16" aria-hidden="true" /></actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent } from "vue";
import { IconArrowRight, IconSparkles, IconX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import statusTag from "@/components/ui/statusTag.vue";
import { getVersionStageLabel } from "@/lib/versionStage";
import updateNotes from "./updateBox.md?raw";

const visible = defineModel<boolean>({ default: false });
const emit = defineEmits<{ opened: []; close: [] }>();
const { version, buildCode, markdown = updateNotes } = defineProps<{ version: string; buildCode: string; markdown?: string }>();
const stageLabel = computed(() => getVersionStageLabel(version));
const messageMarkdown = defineAsyncComponent(() => import("./messageMarkdown.vue"));

const buildTiles = computed(() => {
  // ACT: 构建码仅用于生成稳定的装饰图案，不作为完整性校验。
  let seed = 2166136261;
  for (const character of buildCode) seed = Math.imul(seed ^ character.codePointAt(0)!, 16777619) >>> 0;
  const palettes = [
    ["#f1eadb", "#d1d8bc", "#7d9486", "#c77e69", "#e1b97a", "#475957"],
    ["#ece9e1", "#b9cddd", "#698798", "#d7977a", "#dbc5a1", "#43566e"],
    ["#eee7df", "#cfbfce", "#9a869f", "#c98478", "#d7b579", "#5e6472"],
    ["#eeeade", "#c7d3b6", "#8fa58e", "#dcad73", "#b87f62", "#536b68"],
  ];
  const palette = palettes[seed % palettes.length]!;
  return Array.from({ length: 12 }, () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const colorIndex = (seed >>> 16) % palette.length;
    return {
      background: palette[colorIndex],
      foreground: palette[(colorIndex + 1 + (seed >>> 24) % (palette.length - 1)) % palette.length],
      shape: (seed >>> 8) % 4,
      rotation: (seed >>> 12) % 4 * 90,
    };
  });
});
</script>

<style lang="scss">
.modalDialogPanel.updateBox {
  .modalDialogHeader {
    .updateTitle {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex-wrap: wrap;
      gap: var(--uiSpace8);

      .versionNumber { color: var(--uiTextSecondary); font-weight: 400; overflow-wrap: anywhere; }
    }

    .buildInfo {
      display: inline-flex;
      align-items: baseline;
      justify-content: center;
      flex-wrap: wrap;
      gap: var(--uiSpace6);

      .buildLabel { color: var(--uiTextTertiary); }
      code { color: var(--uiTextSecondary); font-family: var(--uiFontMono); overflow-wrap: anywhere; }
    }

    .closeButton {
      position: absolute;
      top: 16px;
      right: 16px;
      display: grid;
      place-items: center;
      width: 28px;
      height: 28px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      background: transparent;
      cursor: pointer;

      &:hover,
      &:focus-visible {
        outline: 0;
        color: var(--uiTextPrimary);
        background: var(--uiFillDefault);
      }
    }
  }

  .updateBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);

    .artworkSection {
      .buildArtwork {
        display: block;
        width: 100%;
        height: auto;
        overflow: hidden;
        border-radius: var(--uiRadiusMd);
      }
    }

    .releaseSection {
      .releaseTitle {
        margin: 0 0 var(--uiSpace8);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBody);
        font-weight: 600;
      }

      .releaseContent {
        min-height: 120px;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: 1.8;

        &:focus-visible { background: var(--uiFillSubtle); outline: none; }

        .messageMarkdown {
          h1, h2, h3, h4 { font-size: var(--uiFontBody); line-height: 1.7; }
          p, ul, ol { margin-top: var(--uiSpace8); margin-bottom: var(--uiSpace8); }
          ul, ol {
            li {
              padding: 3px 0 3px 2px;

              p { margin: 0; }
            }
          }
          a { overflow-wrap: anywhere; }
          img { max-width: 100%; }
        }
      }
    }
  }

  .confirmButton.actionButton { gap: var(--uiSpace8); }
}
</style>
