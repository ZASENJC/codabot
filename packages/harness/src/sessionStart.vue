<template>
  <section class="sessionStart" :aria-label="`${name} 新会话`" data-quote-skip="1">
    <header class="identity">
      <img :src="logo" :class="{ monochrome: kernel === 'codex' }" width="40" height="40" alt="" />
      <h3 :title="version ? `${name} · ${version}` : name">{{ name }}</h3>
      <div v-if="switchable" class="locations" role="group" :aria-label="`${name} 运行位置`">
        <button type="button" :aria-pressed="!remote" :title="localTitle" @click="remote && emit('switchLocation')">
          <icon-device-desktop :size="15" aria-hidden="true" />本机
        </button>
        <button type="button" :aria-pressed="remote" @click="!remote && emit('switchLocation')">
          <icon-server :size="15" aria-hidden="true" />远程主机
        </button>
      </div>
      <div v-if="!switchable || project || tier" class="contextLine">
        <span v-if="!switchable">
          <icon-server v-if="remote" :size="15" aria-hidden="true" />
          <icon-device-desktop v-else :size="15" aria-hidden="true" />
          {{ remote ? "远程主机" : "本机" }}
        </span>
        <span v-if="project" :title="directory">
          <icon-folder :size="15" aria-hidden="true" />
          <bdi>{{ project }}</bdi>
        </span>
        <span v-if="tier" :title="`账号套餐：${tier}`"><bdi>{{ tier }}</bdi></span>
      </div>
    </header>
    <slot />
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconDeviceDesktop, IconFolder, IconServer } from "@tabler/icons-vue";
import antigravityLogo from "./acp/antigravityLogo.svg";
import deepseekLogo from "./acp/deepseekLogo.svg";
import codexLogo from "./acp/codexLogo.svg";
import claudeCodeLogo from "./cc/claudeCodeLogo.svg";

const props = withDefaults(defineProps<{
  kernel?: "coda" | "agy" | "dsh" | "codex" | "claudeCode";
  name?: string;
  directory?: string;
  version?: string;
  tier?: string;
  remote?: boolean;
  localTitle?: string;
}>(), { kernel: "coda", name: "Coda" });
const emit = defineEmits<{ switchLocation: [] }>();
const logos = { coda: "/logoMark.svg", agy: antigravityLogo, dsh: deepseekLogo, codex: codexLogo, claudeCode: claudeCodeLogo };
const logo = computed(() => logos[props.kernel]);
const switchable = computed(() => props.kernel === "agy" || props.kernel === "codex");
const project = computed(() => props.directory?.split(/[\\/]/).filter(Boolean).pop() || props.directory);
</script>

<style scoped lang="scss">
.sessionStart {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: var(--uiSpace20);
  box-sizing: border-box;
  width: min(100%, 460px);
  margin: auto;
  padding: var(--uiSpace24) 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  .identity {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace12);

    img {
      object-fit: contain;

      &.monochrome {
        .dark & { filter: invert(1); }
      }
    }

    h3 {
      margin: 0;
      font-family: var(--uiFontDisplayFamily);
      font-size: var(--uiFontTitle);
      line-height: var(--uiLineTitle);
      font-weight: 600;
      letter-spacing: -0.012em;
      text-align: center;
    }
  }

  .locations {
    display: inline-flex;
    padding: var(--uiSpace4);
    background: var(--uiFillDefault);
    border-radius: var(--uiRadiusFull);

    button {
      display: inline-flex;
      justify-content: center;
      align-items: center;
      gap: var(--uiSpace6);
      padding: 0 var(--uiSpace12);
      height: var(--uiControlDense);
      border: 0;
      border-radius: inherit;
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-weight: 500;
      cursor: pointer;
      transition: color var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { color: var(--uiTextPrimary); }

      &[aria-pressed="true"] {
        color: var(--uiTextPrimary);
        background: var(--uiSegIndicator);
        cursor: default;
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
      }
    }
  }

  .contextLine {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    max-width: 100%;
    color: var(--uiTextSecondary);

    span {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;

      svg { flex-shrink: 0; }

      bdi {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }
}
</style>
