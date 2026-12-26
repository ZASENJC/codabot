<template>
  <div class="linkFlow" :class="{ live }">
    <div class="flowNode" :title="`${hostAlias}:${remotePath}`">
      <icon-server :size="20" aria-hidden="true" />
      <span class="nodeText"><strong>{{ hostAlias }}</strong><span dir="ltr">{{ baseName(remotePath) }}</span></span>
    </div>
    <div class="flowPath" role="img" :aria-label="`远端可以${abilities.filter(item => item.on).map(item => item.text).join('、')}`">
      <span v-for="item in abilities" :key="item.text" class="ability" :class="{ off: !item.on }" :title="item.title">
        <component :is="item.icon" :size="14" aria-hidden="true" />
      </span>
    </div>
    <div class="flowNode" :title="localPath">
      <icon-device-laptop :size="20" aria-hidden="true" />
      <span class="nodeText"><strong>本机</strong><span dir="ltr">{{ baseName(localPath) }}</span></span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconDeviceLaptop, IconFileText, IconMessage, IconServer, IconTerminal2 } from "@tabler/icons-vue";
import { baseName } from "../sync/syncFormat";

// 联调的方向与能力：远端 → 本机，中间三个图标是远端能做的事；没有联调会话时「提问」变淡。
const props = defineProps<{ hostAlias: string; remotePath: string; localPath: string; session: boolean; live?: boolean }>();
const abilities = computed(() => [
  { icon: IconFileText, text: "读写文件", title: "读写本机工作区里的文件", on: true },
  { icon: IconTerminal2, text: "跑命令", title: "在本机跑命令；远端改动会先直接同步过来，不用提交", on: true },
  { icon: IconMessage, text: "提问", title: props.session ? "向联调会话提问" : "没有联调会话，不能提问", on: props.session },
]);
</script>

<style lang="scss" scoped>
.linkFlow { display: flex; align-items: center; gap: var(--uiSpace8); }

.flowNode {
  display: flex;
  flex: 1 1 0;
  align-items: center;
  gap: var(--uiSpace10);
  min-width: 0;
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);

  > svg { flex-shrink: 0; }
}

.nodeText {
  display: flex;
  flex-direction: column;
  min-width: 0;
  font-size: var(--uiFontCaption);

  > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  strong { color: var(--uiTextPrimary); font-size: var(--uiFontBodySm); font-weight: 600; }
}

.flowPath {
  position: relative;
  display: flex;
  flex-shrink: 0;
  gap: var(--uiSpace4);
  padding-right: var(--uiSpace10);
  color: var(--uiTextSecondary);

  // 末端箭头：指向本机
  &::after {
    position: absolute;
    top: 50%;
    right: 1px;
    width: 6px;
    height: 6px;
    border-top: 1.5px solid var(--uiTextTertiary);
    border-right: 1.5px solid var(--uiTextTertiary);
    content: "";
    transform: translateY(-50%) rotate(45deg);
  }
}

.ability {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);

  &.off { opacity: 0.35; }
}

.live .ability:not(.off) { background: var(--uiInfoTint, var(--uiFillDefault)); color: var(--uiInfoText); }
</style>
