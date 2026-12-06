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
        <label v-for="item in deliveryOptions" :key="item.value" class="radioRow">
          <input v-model="delivery" type="radio" name="syncDelivery" :value="item.value" />
          <span class="radioText">{{ item.label }}<span class="hint">{{ item.hint }}</span></span>
        </label>
        <p v-if="switchingToLive" class="hint">保存时会先排空两端：把本机待推回的改动推到远端并核对一致，存在冲突时不会切换。</p>
      </div>

      <div class="block">
        <span class="blockTitle">同步范围</span>
        <filterEditor v-model="filter" :platformMismatch="''" />
      </div>

      <div class="block">
        <span class="blockTitle">熔断阈值</span>
        <label class="checkRow"><input v-model="limits.enabled" type="checkbox" />单批改动过大时自动暂停</label>
        <div v-if="limits.enabled" class="limitGrid">
          <label class="limitItem">新增或变更文件数<input v-model.number="limits.addFiles" class="fieldInput" type="number" min="1" aria-label="新增文件数上限" /></label>
          <label class="limitItem">新增体积（MiB）<input v-model.number="addMib" class="fieldInput" type="number" min="1" aria-label="新增体积上限" /></label>
          <label class="limitItem">删除文件数<input v-model.number="limits.deleteFiles" class="fieldInput" type="number" min="1" aria-label="删除文件数上限" /></label>
          <label class="limitItem">删除占比（%）<input v-model.number="deletePercent" class="fieldInput" type="number" min="1" max="100" aria-label="删除占比上限" /></label>
        </div>
        <p class="hint">切换分支或历史改写导致的暂停不受此开关影响。</p>
      </div>

      <div class="block">
        <span class="blockTitle">构建预设</span>
        <presetEditor v-model="presets" />
      </div>

      <label class="checkRow"><input v-model="autoResume" type="checkbox" />重新连接主机后自动恢复同步</label>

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
import type { HarnessSyncBuildPreset, HarnessSyncDelivery, HarnessSyncFilter, HarnessSyncLimits } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import filterEditor from "./filterEditor.vue";
import presetEditor from "./presetEditor.vue";
import { deleteBinding, syncErrorText, updateBinding } from "./syncApi";
import { ruleProblems } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const { toast, components: { modalDialog, actionButton } } = useHost();
const store = useSyncStore();

const status = computed(() => store.bindings.value[store.settingsId.value]);
const filter = ref<HarnessSyncFilter>({ mode: "gitignore" });
const limits = reactive<HarnessSyncLimits>({ enabled: true, addFiles: 2000, addBytes: 0, deleteFiles: 200, deleteRatio: 0.05 });
const presets = ref<HarnessSyncBuildPreset[]>([]);
const autoResume = ref(true);
const delivery = ref<HarnessSyncDelivery>("mirror");
const deliveryOptions: { value: HarnessSyncDelivery; label: string; hint: string }[] = [
  { value: "mirror", label: "单向镜像", hint: "远端改动自动同步到本机；本机改动先进入「待推回」，交接给远端时才推送。" },
  { value: "live", label: "实时双向", hint: "两端改动都自动同步。同一时刻只有一个写者；非写者一侧的写入照常同步，但会记为越权写。两端改了同一文件时进入冲突，不覆盖任何一方。" },
];
const switchingToLive = computed(() => delivery.value === "live" && status.value?.binding.delivery === "mirror");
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
  autoResume.value = current.binding.autoResume;
  delivery.value = current.binding.delivery;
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
    const result = await updateBinding(status.value.binding.bindingId, { filter: cleanFilter(), limits: { ...limits }, buildPresets: cleanPresets.value, autoResume: autoResume.value, delivery: delivery.value });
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
.radioRow { display: flex; align-items: flex-start; gap: var(--uiSpace6); color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.radioText { display: flex; flex-direction: column; gap: var(--uiSpace2); }
.checkRow { display: flex; align-items: center; gap: var(--uiSpace6); color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.limitGrid { display: grid; grid-template-columns: 1fr 1fr; gap: var(--uiSpace8); }
.limitItem { display: flex; flex-direction: column; gap: var(--uiSpace4); color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.fieldInput { @include fieldInput; }
.notice { @include noticeBox("Danger"); margin: 0; }
.dangerBlock { padding-top: var(--uiSpace8); }
.chip { @include chipButton; align-self: flex-start; }
</style>
