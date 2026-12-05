<template>
  <modalDialog
    :modelValue="modelValue"
    title="从 ~/.ssh/config 导入"
    width="520px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => emit('update:modelValue', value)">
    <p v-if="loading" class="hint" role="status">正在读取 ~/.ssh/config …</p>
    <p v-else-if="message" class="error" role="alert">{{ message }}</p>
    <template v-else-if="preview">
      <p v-if="!preview.entries.length" class="hint">没有可导入的主机条目。</p>
      <ul v-else class="entryList" aria-label="可导入的主机">
        <li v-for="entry in preview.entries" :key="entry.alias">
          <label class="entryRow" :class="{ disabled: entry.exists }">
            <input v-model="selected" type="checkbox" :value="entry.alias" :disabled="entry.exists" />
            <span class="entryAlias">{{ entry.alias }}</span>
            <span class="entryTarget" dir="ltr">{{ entry.username }}@{{ entry.host }}:{{ entry.port }}</span>
            <span v-if="entry.exists" class="entryTag">已存在</span>
            <span v-else-if="entry.proxyJump" class="entryTag" :title="`ProxyJump ${entry.proxyJump}`">跳板机</span>
          </label>
        </li>
      </ul>
      <section v-if="preview.unsupported.length" class="unsupported" aria-label="未支持的配置">
        <span class="unsupportedTitle">以下配置暂不支持，已忽略</span>
        <ul>
          <li v-for="(item, index) in preview.unsupported" :key="index">{{ item }}</li>
        </ul>
      </section>
    </template>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="emit('update:modelValue', false)">取消</actionButton>
      <actionButton variant="ink" size="small" :disabled="!selected.length" :loading="importing" @click="runImport">
        导入所选（{{ selected.length }}）
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { ref, watch } from "vue";
import type { HarnessRemoteImportPreview } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { errorMessage, importHosts, previewImport } from "./remoteApi";

const { components: { modalDialog, actionButton } } = useHost();

const props = defineProps<{ modelValue: boolean }>();
const emit = defineEmits<{ "update:modelValue": [value: boolean]; imported: [] }>();

const preview = ref<HarnessRemoteImportPreview>();
const selected = ref<string[]>([]);
const loading = ref(false);
const importing = ref(false);
const message = ref("");

watch(() => props.modelValue, async open => {
  if (!open) return;
  preview.value = undefined;
  selected.value = [];
  message.value = "";
  loading.value = true;
  try {
    preview.value = await previewImport();
    selected.value = preview.value.entries.filter(item => !item.exists).map(item => item.alias);
  } catch (error) {
    message.value = errorMessage(error, "读取 ~/.ssh/config 失败");
  } finally {
    loading.value = false;
  }
}, { immediate: true });

async function runImport() {
  importing.value = true;
  try {
    await importHosts(selected.value);
    emit("imported");
    emit("update:modelValue", false);
  } catch (error) {
    message.value = errorMessage(error, "导入失败");
  } finally {
    importing.value = false;
  }
}
</script>

<style lang="scss" scoped>
.hint {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
}

.error {
  margin: 0;
  color: var(--uiDangerText);
  font-size: var(--uiFontBodySm);
}

.entryList {
  max-height: 280px;
  margin: 0;
  padding: 0;
  overflow-y: auto;
  list-style: none;
}

.entryRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 30px;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusSm);
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  &:hover {
    background: var(--uiFillSubtle);
  }

  &.disabled {
    color: var(--uiTextDisabled);
    cursor: default;
  }

  .entryAlias {
    font-weight: 600;
  }

  .entryTarget {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .entryTag {
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }
}

.unsupported {
  margin-top: var(--uiSpace10);
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontCaption);

  .unsupportedTitle {
    font-weight: 600;
  }

  ul {
    margin: var(--uiSpace4) 0 0;
    padding-left: var(--uiSpace16);
  }
}
</style>
