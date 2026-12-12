<template>
  <div class="handoffMenu" :class="{ compact }" data-quote-skip="1">
    <div class="primaryActions">
      <component :is="actionButton" variant="ink" size="small" @click="askCoda">
        <icon-message-circle :size="15" aria-hidden="true" />
        <span>发给 Coda</span>
      </component>

      <component
        :is="popoverPanel"
        popperClass="newsDrawerOverlay"
        v-if="harnessAvailable"
        v-model:visible="harnessPickerOpen"
        placement="top-start"
        :width="280"
        panelLabel="选择 Harness 目标工程">
        <template #reference>
          <component :is="actionButton" variant="secondary" size="small">
            <icon-terminal2 :size="15" aria-hidden="true" />
            <span>发给 Harness</span>
          </component>
        </template>
        <div class="harnessPopoverBody">
          <div class="popoverSectionTitle">预填调研草稿到工程（不自动发送）</div>
          <div v-if="harnessProjects.length > 0" class="projectList">
            <button
              v-for="(project, index) in harnessProjects"
              :key="project.directory"
              type="button"
              class="projectRow"
              :class="{ selected: selectedDirectory === project.directory || (!selectedDirectory && index === 0) }"
              @click="sendToHarness(project.directory)">
              <span class="projectInfo">
                <span class="projectName">{{ project.name }}</span>
                <span class="projectPath">{{ project.directory }}</span>
              </span>
              <icon-check
                v-if="selectedDirectory === project.directory || (!selectedDirectory && index === 0)"
                :size="15"
                class="projectCheck"
                aria-hidden="true" />
            </button>
          </div>
          <button v-else type="button" class="projectRow" @click="sendToHarness(undefined)">
            <span class="projectInfo">
              <span class="projectName">打开 Coda Harness</span>
              <span class="projectPath">尚未登记工程，进入后选择工程即可</span>
            </span>
          </button>
        </div>
      </component>

      <component
        :is="actionButton"
        v-else
        variant="secondary"
        size="small"
        @click="warnHarnessUnavailable">
        <icon-terminal2 :size="15" aria-hidden="true" />
        <span>发给 Harness</span>
      </component>
    </div>

    <div class="secondaryActions">
      <component
        :is="actionButton"
        variant="ghost"
        size="compact"
        iconOnly
        :aria-label="item.bookmarkedAt ? '取消收藏' : '收藏'"
        :title="item.bookmarkedAt ? '取消收藏' : '收藏'"
        @click="toggleBookmark">
        <icon-bookmark-filled v-if="item.bookmarkedAt" :size="16" aria-hidden="true" />
        <icon-bookmark v-else :size="16" aria-hidden="true" />
      </component>
      <component
        :is="actionButton"
        variant="ghost"
        size="compact"
        iconOnly
        :aria-label="item.readLaterAt ? '移出稍后看' : '稍后看'"
        :title="item.readLaterAt ? '移出稍后看' : '稍后看'"
        @click="toggleReadLater">
        <icon-clock :size="16" aria-hidden="true" />
      </component>
      <component
        :is="actionButton"
        variant="ghost"
        size="compact"
        iconOnly
        :loading="remembering"
        aria-label="沉淀到长期记忆"
        title="沉淀到长期记忆"
        @click="rememberCurrent">
        <icon-brain :size="16" aria-hidden="true" />
      </component>
      <component
        :is="actionButton"
        variant="ghost"
        size="compact"
        iconOnly
        aria-label="在浏览器中打开"
        title="在浏览器中打开原文"
        @click="openExternal">
        <icon-external-link :size="16" aria-hidden="true" />
      </component>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import {
  IconBookmark,
  IconBookmarkFilled,
  IconBrain,
  IconCheck,
  IconClock,
  IconExternalLink,
  IconMessageCircle,
  IconTerminal2,
} from "@tabler/icons-vue";
import type { NewsItem } from "@coda/contracts/news";
import { buildUntrustedNewsDraft } from "../draft";
import { useNewsHost } from "../host";
import { useNewsStore } from "../store";

const props = withDefaults(defineProps<{
  item: NewsItem;
  compact?: boolean;
}>(), {
  compact: false,
});

const host = useNewsHost();
const store = useNewsStore();
const actionButton = host.components.actionButton;
const popoverPanel = host.components.popoverPanel;

const harnessPickerOpen = ref(false);
const remembering = ref(false);

const harnessAvailable = computed(() => host.harnessAvailable.value);
const harnessProjects = computed(() => host.harnessProjects.value);
const selectedDirectory = computed(() => host.activeHarnessDirectory?.value || harnessProjects.value[0]?.directory);

function askCoda() {
  const prompt = buildUntrustedNewsDraft(props.item, { target: "coda" });
  void host.askCoda({ prompt });
}

function sendToHarness(directory: string | undefined) {
  harnessPickerOpen.value = false;
  const prompt = buildUntrustedNewsDraft(props.item, { target: "harness" });
  void host.sendToHarness({ directory, prompt });
}

function warnHarnessUnavailable() {
  host.toast.warning("Coda Harness 未启用或不可用，可在「设置 → 模块」开启");
}

function toggleBookmark() {
  void store.setReadState(props.item.id, { bookmarked: !props.item.bookmarkedAt });
}

function toggleReadLater() {
  void store.setReadState(props.item.id, { readLater: !props.item.readLaterAt });
}

async function rememberCurrent() {
  if (remembering.value) return;
  remembering.value = true;
  try {
    await store.remember(props.item.id);
  } finally {
    remembering.value = false;
  }
}

function openExternal() {
  void host.openExternal(props.item.url);
}
</script>

<style scoped lang="scss">
.handoffMenu {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
  padding-top: var(--uiSpace10);
  border-top: 1px solid var(--uiBorderSubtle);

  .primaryActions {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
  }

  .secondaryActions {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
    margin-left: auto;
  }
}

.harnessPopoverBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  .popoverSectionTitle {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    padding: 0 var(--uiSpace6);
  }

  .projectList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    max-height: 220px;
    overflow-y: auto;
  }

  .projectRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    width: 100%;
    padding: var(--uiSpace8) var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: transparent;
    color: var(--uiTextPrimary);
    text-align: left;
    cursor: pointer;

    &:hover {
      background: var(--uiFillSubtle);
    }

    &.selected {
      background: var(--uiFillDefault);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .projectInfo {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
  }

  .projectName {
    font-size: var(--uiFontLabel);
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .projectPath {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .projectCheck {
    flex-shrink: 0;
    color: var(--uiAccent);
  }
}
</style>
