<template>
  <div class="deviceScreen">
    <inlineAlert v-if="alert" class="panelAlert" :title="alert" type="error" showIcon />

    <div class="settingRow">
      <div class="settingRowText">
        <div :id="enabledId" class="settingRowTitle">启用设备屏幕</div>
        <div class="settingRowDesc">用 UU 远程连入本机时，自动按对方设备的屏幕建一块虚拟屏，并让窗口铺满。{{ view?.driver ? "连入后请在 UU 中切换到这块屏幕" : "UU 会自动切到这块屏幕，切换时电脑屏幕会闪一下" }}，UU 的多屏功能可能需要会员。</div>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="settings?.enabled ?? false"
          :loading="saving"
          :disabled="!view?.supported || (view.driver === 'unavailable' && !settings?.enabled)"
          :aria-labelledby="enabledId"
          @change="value => save({ enabled: value })" />
      </div>
    </div>

    <div v-if="view?.driver" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">虚拟显示驱动</div>
        <div class="settingRowDesc">{{ driverTexts[view.driver] }}</div>
      </div>
      <div v-if="view.driver !== 'unavailable'" class="settingRowControl">
        <actionButton v-if="view.driver !== 'ready'" variant="secondary" size="medium" compactTouch :loading="changing" @click="installDriver">{{ view.driver === "outdated" ? "更新" : "安装" }}</actionButton>
        <actionButton v-if="view.driver !== 'missing'" size="medium" compactTouch :disabled="changing" @click="removeDriver">卸载</actionButton>
      </div>
    </div>

    <template v-if="settings?.enabled">
      <div v-if="state && !state.permitted" class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">辅助功能权限</div>
          <div class="settingRowDesc">移动窗口和识别设备需要此权限。请在系统设置中允许 Coda Bot。</div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch @click="openPermission">打开系统设置</actionButton>
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">当前状态</div>
          <div class="settingRowDesc" aria-live="polite">{{ statusText }}</div>
        </div>
        <div v-if="state?.device" class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch :loading="acting" @click="run({ type: 'stop' })">立即结束</actionButton>
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <div :id="mainId" class="settingRowTitle">设为主屏</div>
          <div class="settingRowDesc">虚拟屏一直保留并作为主屏，UU 连入后直接显示它。</div>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="settings.mainScreen" :loading="saving" :aria-labelledby="mainId" @change="changeMainScreen" />
        </div>
      </div>

      <div class="settingSubTitle deviceHeading">
        <span>设备</span>
        <actionButton compactTouch @click="edit()">
          <icon-plus :size="14" aria-hidden="true" />
          <span>添加</span>
        </actionButton>
      </div>
      <div v-if="!settings.devices.length" class="settingRowDesc">设备首次连入时自动添加，也可以手动添加。</div>
      <div v-for="device in settings.devices" :key="device.name" class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">{{ device.name }}</div>
          <div class="settingRowDesc">{{ describe(device) }}</div>
        </div>
        <div class="settingRowControl">
          <span v-if="state?.device === device.name" class="settingTag">使用中</span>
          <actionButton v-else variant="secondary" compactTouch :disabled="acting || !state" @click="run({ type: 'start', device: device.name })">立即准备</actionButton>
          <actionButton iconOnly compactTouch :aria-label="`编辑 ${device.name}`" @click="edit(device)"><icon-pencil :size="16" aria-hidden="true" /></actionButton>
          <actionButton iconOnly compactTouch :aria-label="`删除 ${device.name}`" :disabled="saving" @click="remove(device)"><icon-trash :size="16" aria-hidden="true" /></actionButton>
        </div>
      </div>
    </template>

    <modalDialog v-model="editing" :title="originalName ? '编辑设备' : '添加设备'" width="440px">
      <div class="deviceForm">
        <formField label="名称" :forId="nameId">
          <textInput :id="nameId" v-model="draft.name" :maxlength="100" :disabled="Boolean(originalName)" placeholder="与 UU 中显示的设备名称一致" />
        </formField>
        <formField label="类型">
          <segmentedRadio :modelValue="draft.kind" :options="kinds" block aria-label="设备类型" @change="changeKind" />
        </formField>
        <formField label="常见设备" :forId="presetId">
          <selectBox :id="presetId" :modelValue="preset" placeholder="自定义尺寸" filterable ariaLabel="常见设备" @update:modelValue="value => applyPreset(String(value))">
            <selectGroup v-for="group in devicePresets[draft.kind]" :key="group.label" :label="group.label">
              <selectOption v-for="item in group.items" :key="sizeKey(item)" :value="sizeKey(item)" :label="item.label">
                <span class="presetOption"><span>{{ item.label }}</span><small>{{ sizeKey(item) }}</small></span>
              </selectOption>
            </selectGroup>
          </selectBox>
        </formField>
        <formField :label="draft.kind === 'computer' ? '屏幕分辨率' : '竖拿时的屏幕尺寸（点）'">
          <div class="sizeFields">
            <numberInput v-model="draft.width" :min="200" :max="8000" :precision="0" controlsPosition="right" aria-label="宽" />
            <span aria-hidden="true">×</span>
            <numberInput v-model="draft.height" :min="200" :max="8000" :precision="0" controlsPosition="right" aria-label="高" />
          </div>
        </formField>
        <template v-if="draft.kind !== 'computer'">
          <div class="optionRow"><span>竖屏</span><toggleSwitch v-model="draft.portrait" aria-label="竖屏" /></div>
          <div class="optionRow"><span>横屏</span><toggleSwitch v-model="draft.landscape" aria-label="横屏" /></div>
        </template>
        <div class="optionRow">
          <span>触摸模式<small>窗口铺满，滑动滚动，长按右键</small></span>
          <toggleSwitch v-model="draft.touch" aria-label="触摸模式" />
        </div>
      </div>
      <template #footer>
        <actionButton size="medium" compactTouch @click="editing = false">取消</actionButton>
        <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="!draft.name.trim()" @click="saveDevice">保存</actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, useId } from "vue";
import { IconPencil, IconPlus, IconTrash } from "@tabler/icons-vue";
import { changeDriver, runDeviceScreen, saveDeviceScreen, useDeviceScreen, type Device, type DeviceKind, type DeviceScreenAction, type DeviceScreenPatch } from "@/components/deviceScreen/deviceScreenApi";
import { devicePresets } from "@/components/deviceScreen/devicePresets";
import { openRemoteDesktopPrivacy } from "@/components/remoteDesktop/remoteDesktopApi";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import numberInput from "@/components/ui/numberInput.vue";
import segmentedRadio from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";

const kinds: { value: DeviceKind; label: string }[] = [
  { value: "phone", label: "手机" },
  { value: "tablet", label: "平板" },
  { value: "computer", label: "电脑" },
];
const defaults: Record<DeviceKind, Pick<Device, "width" | "height" | "portrait" | "landscape" | "touch">> = {
  phone: { width: 402, height: 874, portrait: true, landscape: false, touch: true },
  tablet: { width: 820, height: 1180, portrait: true, landscape: false, touch: true },
  computer: { width: 1920, height: 1080, portrait: false, landscape: false, touch: false },
};

const driverTexts = {
  ready: "已安装",
  missing: "建立虚拟屏需要先安装驱动",
  outdated: "已安装的驱动版本不匹配，更新后才能使用",
  unavailable: "此版本没有附带驱动，暂时无法建立虚拟屏",
};

const props = defineProps<{ visible?: boolean }>();
const enabledId = useId();
const mainId = useId();
const nameId = useId();
const presetId = useId();
const { view, error, accept, refresh } = useDeviceScreen(() => Boolean(props.visible));
const settings = computed(() => view.value?.settings);
const state = computed(() => view.value?.state);
const alert = computed(() => error.value || view.value?.error || state.value?.message || "");
const saving = ref(false);
const acting = ref(false);
const changing = ref(false);

const statusText = computed(() => {
  const now = state.value;
  if (!now) return "正在启动";
  const screen = now.screens.find(item => item.id === now.current)?.name;
  if (screen && !now.connected && settings.value?.mainScreen) return `「${screen}」常驻为主屏，关闭「设为主屏」即可恢复原来的屏幕`;
  if (screen) return now.selected ? `正在显示「${screen}」` : `「${screen}」已就绪，请在 UU 中切换到这块屏幕${view.value?.driver ? "，再点一下画面" : ""}`;
  if (now.connected) return now.controller ? `${now.controller} 已连入` : "已连入，未读到设备名称";
  return now.uuRunning ? "等待设备连入" : "UU 远程未运行";
});

function describe(device: Device) {
  const parts = [kinds.find(item => item.value === device.kind)?.label, `${device.width}×${device.height}`];
  if (device.portrait) parts.push("竖屏");
  if (device.landscape) parts.push("横屏");
  if (device.touch) parts.push("触摸");
  if (!device.confirmed) parts.push("尺寸待确认");
  return parts.join(" · ");
}

async function save(patch: DeviceScreenPatch) {
  saving.value = true;
  try {
    accept(await saveDeviceScreen(patch));
    return true;
  } catch (cause) {
    toast.error((cause as Error).message);
    return false;
  } finally {
    saving.value = false;
  }
}

async function run(action: DeviceScreenAction) {
  acting.value = true;
  try {
    await runDeviceScreen(action);
    await refresh();
  } catch (cause) {
    toast.error((cause as Error).message);
  } finally {
    acting.value = false;
  }
}

async function change(install: boolean) {
  changing.value = true;
  try {
    accept(await changeDriver(install));
    toast.success(install ? "驱动已安装" : "驱动已卸载");
  } catch (cause) {
    toast.error((cause as Error).message);
  } finally {
    changing.value = false;
  }
}

async function installDriver() {
  const confirmed = await confirmDialog.confirm(
    "驱动由 Coda Bot 自行签名。安装时会把它的证书加入本机「受信任的根证书颁发机构」和「受信任的发布者」，对这台电脑的所有用户生效。接下来系统会请求管理员授权，屏幕可能短暂闪烁。卸载驱动时一并移除证书。",
    "安装虚拟显示驱动",
    { confirmButtonText: "继续", type: "warning" },
  ).then(() => true, () => false);
  if (confirmed) await change(true);
}

async function removeDriver() {
  const confirmed = await confirmDialog.confirm("驱动和它的证书会从这台电脑移除，之后无法建立虚拟屏。", "卸载虚拟显示驱动", {
    confirmButtonText: "卸载",
    confirmVariant: "danger",
  }).then(() => true, () => false);
  if (confirmed) await change(false);
}

async function openPermission() {
  try {
    await openRemoteDesktopPrivacy("accessibility");
  } catch {
    toast.error("无法打开系统设置，请在「隐私与安全性」中手动允许");
  }
}

async function changeMainScreen(value: boolean) {
  if (value) {
    const confirmed = await confirmDialog.confirm(
      "新窗口和登录框会出现在虚拟屏上，本机显示器变为扩展屏。关闭此项或停用设备屏幕即可恢复。",
      "设为主屏",
      { confirmButtonText: "设为主屏", type: "warning" },
    ).then(() => true, () => false);
    if (!confirmed) return;
  }
  await save({ mainScreen: value });
}

const editing = ref(false);
const originalName = ref("");
const draft = ref<Device>(blank());

function blank(): Device {
  return { name: "", kind: "phone", ...defaults.phone, serial: 0, confirmed: true };
}

function edit(device?: Device) {
  originalName.value = device?.name ?? "";
  draft.value = device ? { ...device, confirmed: true } : blank();
  editing.value = true;
}

function changeKind(kind: DeviceKind) {
  draft.value = { ...draft.value, kind, ...defaults[kind] };
}

const sizeKey = (size: { width: number; height: number }) => `${size.width}×${size.height}`;
/** 尺寸与某个常见设备一致时选中它，手动改过则显示为自定义。 */
const preset = computed(() => {
  const key = sizeKey(draft.value);
  return devicePresets[draft.value.kind].some(group => group.items.some(item => sizeKey(item) === key)) ? key : null;
});

function applyPreset(key: string) {
  const item = devicePresets[draft.value.kind].flatMap(group => group.items).find(candidate => sizeKey(candidate) === key);
  if (item) draft.value = { ...draft.value, width: item.width, height: item.height };
}

async function saveDevice() {
  const next = { ...draft.value, name: draft.value.name.trim() };
  const devices = settings.value?.devices ?? [];
  const known = devices.some(item => item.name === originalName.value);
  const saved = await save({ devices: known ? devices.map(item => item.name === originalName.value ? next : item) : [...devices, next] });
  if (saved) editing.value = false;
}

async function remove(device: Device) {
  const confirmed = await confirmDialog.confirm(`删除「${device.name}」的屏幕配置？`, "删除设备", {
    confirmButtonText: "删除",
    confirmVariant: "danger",
  }).then(() => true, () => false);
  if (confirmed) await save({ devices: settings.value?.devices.filter(item => item.name !== device.name) });
}
</script>

<style scoped lang="scss">
.panelAlert { margin-bottom: var(--uiSpace8); }
.deviceHeading { justify-content: space-between; }

.deviceForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.presetOption {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace16);

  small {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
  }
}

.sizeFields,
.optionRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.optionRow {
  justify-content: space-between;

  small {
    display: block;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
  }
}
</style>
