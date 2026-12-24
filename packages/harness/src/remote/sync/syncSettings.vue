<template>
  <modalDialog
    :modelValue="Boolean(status)"
    title="同步设置"
    width="560px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) store.settingsId.value = ''; }">
    <div v-if="status" class="settings">
      <p class="pathLine" dir="ltr" :title="status.binding.localDirectory">{{ status.binding.localDirectory }} ↔ {{ status.hostAlias }}:{{ status.binding.remotePath }}</p>

      <div class="block">
        <span class="blockTitle">同步方式</span>
        <p class="modeText">只按 Git 同步：两端只交换提交，点「同步到本机」或「推到远端」才进行，未提交的改动不会传输。</p>
        <p class="hint">在状态条停止同步后，重启 Coda 或重新连接主机仍保持停止，点「恢复同步」才重新检测。</p>
      </div>

      <div class="block">
        <span class="blockTitle">联调直接同步的范围</span>
        <p class="hint">联调期间，选中的终端跑本机命令前会把远端未提交的文件也直接同步过来；以下两项只用于这种情况。</p>
        <filterEditor v-model="filter" :platformMismatch="''" />
      </div>

      <div class="block">
        <span class="blockTitle">联调直接同步的上限</span>
        <checkBox v-model="limits.enabled" class="checkRow">一次同步改动过多时先停下，等你确认</checkBox>
        <div v-if="limits.enabled" class="limitGrid">
          <label class="limitItem">新增或变更文件数<input v-model.number="limits.addFiles" class="fieldInput" type="number" min="1" aria-label="新增文件数上限" /></label>
          <label class="limitItem">新增体积（MiB）<input v-model.number="addMib" class="fieldInput" type="number" min="1" aria-label="新增体积上限" /></label>
          <label class="limitItem">删除文件数<input v-model.number="limits.deleteFiles" class="fieldInput" type="number" min="1" aria-label="删除文件数上限" /></label>
          <label class="limitItem">删除占比（%）<input v-model.number="deletePercent" class="fieldInput" type="number" min="1" max="100" aria-label="删除占比上限" /></label>
        </div>
      </div>

      <div class="block">
        <span class="blockTitle">构建预设</span>
        <presetEditor v-model="presets" />
      </div>

      <p v-if="error" class="notice danger" role="alert">{{ error }}</p>

      <div class="block dangerBlock">
        <span class="blockTitle">删除同步绑定</span>
        <p class="hint">只解除本机目录与远端目录的同步关系并停止监听，不会删除本机或远端的任何文件，回收目录会按保留期清理。之后可重新开启同步。</p>
        <button type="button" class="chip danger" :disabled="deleting" @click="removeBinding">{{ confirmingDelete ? "确认删除绑定（不删除文件）" : "删除同步绑定" }}</button>
      </div>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="store.settingsId.value = ''">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="saving" :disabled="!canSave" @click="save">保存</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import type { HarnessSyncBuildPreset, HarnessSyncFilter, HarnessSyncLimits } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import filterEditor from "./filterEditor.vue";
import presetEditor from "./presetEditor.vue";
import { deleteBinding, syncErrorText, updateBinding } from "./syncApi";
import { ruleProblems } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const { toast, components: { modalDialog, actionButton, checkBox } } = useHost();
const store = useSyncStore();

const status = computed(() => store.bindings.value[store.settingsId.value]);
const filter = ref<HarnessSyncFilter>({ mode: "gitignore" });
const limits = reactive<HarnessSyncLimits>({ enabled: true, addFiles: 2000, addBytes: 0, deleteFiles: 200, deleteRatio: 0.05 });
const presets = ref<HarnessSyncBuildPreset[]>([]);
const saving = ref(false);
const deleting = ref(false);
const confirmingDelete = ref(false);
const error = ref("");

const mib = 1024 * 1024;
const addMib = computed({
  get: () => Math.round(limits.addBytes / mib),
  set: value => { limits.addBytes = Math.max(1, Math.round(Number(value) || 1)) * mib; },
});
const deletePercent = computed({
  get: () => Math.round(limits.deleteRatio * 100),
  set: value => { limits.deleteRatio = Math.min(1, Math.max(0.01, (Number(value) || 1) / 100)); },
});

// 只在打开另一个绑定时载入表单，避免事件刷新覆盖正在编辑的内容。
watch(() => store.settingsId.value, id => {
  const current = store.bindings.value[id];
  confirmingDelete.value = false;
  error.value = "";
  if (!current) return;
  filter.value = JSON.parse(JSON.stringify(current.binding.filter)) as HarnessSyncFilter;
  Object.assign(limits, current.binding.limits);
  presets.value = current.binding.buildPresets.map(item => ({ ...item }));
}, { immediate: true });

const cleanPresets = computed(() => presets.value.map(item => ({ ...item, name: item.name.trim(), command: item.command.trim() })).filter(item => item.name || item.command));
const canSave = computed(() => {
  if (saving.value || !status.value) return false;
  if (filter.value.mode === "custom" && ruleProblems(filter.value.rules).length) return false;
  return cleanPresets.value.every(item => item.name && item.command);
});

function cleanFilter(): HarnessSyncFilter {
  const next = { ...filter.value };
  if (next.mode === "custom") next.rules = (next.rules ?? []).map(item => item.trimEnd()).filter(item => item.trim());
  return next;
}

async function save() {
  if (!status.value || !canSave.value) return;
  saving.value = true;
  error.value = "";
  try {
    const result = await updateBinding(status.value.binding.bindingId, { filter: cleanFilter(), limits: { ...limits }, buildPresets: cleanPresets.value });
    store.apply(result);
    toast.success("同步设置已保存");
    store.settingsId.value = "";
  } catch (failure) {
    error.value = syncErrorText(failure, "保存同步设置失败");
  } finally {
    saving.value = false;
  }
}

async function removeBinding() {
  if (!status.value) return;
  if (!confirmingDelete.value) { confirmingDelete.value = true; return; }
  deleting.value = true;
  try {
    const id = status.value.binding.bindingId;
    await deleteBinding(id);
    store.remove(id);
    toast.success("已删除同步绑定，文件均未改动");
  } catch (failure) {
    error.value = syncErrorText(failure, "删除同步绑定失败");
  } finally {
    deleting.value = false;
    confirmingDelete.value = false;
  }
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.settings {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-height: 66vh;
  overflow-y: auto;
}

.pathLine {
  margin: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.block { display: flex; flex-direction: column; gap: var(--uiSpace6); }
.blockTitle { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
.hint { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.modeText { margin: 0; color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.settings .checkRow { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.limitGrid { display: grid; grid-template-columns: 1fr 1fr; gap: var(--uiSpace8); }
.limitItem { display: flex; flex-direction: column; gap: var(--uiSpace4); color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.fieldInput { @include fieldInput; }
.notice { @include noticeBox("Danger"); margin: 0; }
.dangerBlock { padding-top: var(--uiSpace8); }
.chip { @include chipButton; align-self: flex-start; }
</style>
