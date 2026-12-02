<template>
  <modalDialog v-model="visible" modalClass="deviceConnectOverlay" width="420px" alignCenter :closeOnClickModal="!submitting" :closeOnPressEscape="!submitting" :showClose="!submitting">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-devices /></span>
      <span :id="titleId" :class="titleClass">设备互联</span>
    </template>
    <div class="mobileConnect" :aria-busy="loading">
      <loadingMask :loading="loading" />
      <segmentedRadio v-if="choosingConnection" class="inputModes" :modelValue="view" :options="connectionModes" :disabled="loading || submitting" block aria-label="连接方式" @change="onModeChange">
        <template #option="{ option }">
          <span class="modeOption"><component :is="option.icon" :size="16" aria-hidden="true" />{{ option.label }}</span>
        </template>
      </segmentedRadio>
      <div class="connectionBody">
      <section v-if="!deviceConnectionSupported" class="connectionInfo" aria-label="设备互联说明">
        <icon-device-desktop :size="40" aria-hidden="true" />
        <p class="description">请使用桌面端或 Android 客户端连接其他设备。</p>
      </section>
      <section v-else-if="view === 'current'" class="connectionInfo" aria-label="当前连接">
        <icon-device-desktop :size="40" aria-hidden="true" />
        <statusTag :tone="mobileConnection.online === true ? mobileConnectionVersionWarning ? 'warning' : 'success' : mobileConnection.online === false ? 'danger' : 'info'">{{ mobileConnectionLabel }}</statusTag>
        <h3>{{ mobileConnection.name || 'Coda Bot' }}</h3>
        <code>{{ mobileConnection.kind === 'relay' ? (mobileConnection.transport === 'lan' ? `内网接力直连 · ${mobileConnection.url}` : '云端接力中继 · 自动切换') : mobileConnection.url }}</code>
        <p v-if="mobileConnection.kind === 'relay'" class="description">
          当前走账号接力链路：同一内网自动直连、外出自动切换云端中继；<strong>仅可使用当前登录账号有权限的站点模型（禁用自定义模型）</strong>。
        </p>
        <p v-else class="description">
          当前走用户配对连接（{{ mobileConnection.pairedConnection?.isPublic ? '公网 HTTPS 部署' : '同一 Wi-Fi 内网' }}）：<strong>允许使用自定义供应商模型与已登录账号站点模型</strong>。
        </p>
        <p v-if="mobileConnection.pairedConnection?.shortFingerprint" class="description">
          加密直连证书核对码：<code dir="ltr">{{ mobileConnection.pairedConnection.shortFingerprint }}</code>
        </p>
        <p v-if="mobileConnection.online !== true" class="description">{{ mobileConnection.online === false ? '无法连接，请检查对方是否运行及网络。' : '正在连接…' }}</p>
        <inlineAlert v-if="mobileConnectionVersionWarning" :title="mobileConnectionVersionWarning" type="warning" showIcon />
        <div class="connectionActions">
          <actionButton variant="ink" size="medium" :disabled="submitting" @click="chooseOtherDevice">切换连接 / 账号接力</actionButton>
          <actionButton
            v-if="mobileConnection.kind === 'relay' && mobileConnection.pairedConnection"
            variant="secondary"
            size="medium"
            :loading="submitting"
            @click="reconnectSavedDirect"
          >
            切回配对连接
          </actionButton>
          <actionButton variant="secondary" size="medium" :loading="submitting" @click="disconnect(false)">{{ isMobile ? "断开电脑" : "断开并独立运行" }}</actionButton>
          <actionButton
            v-if="mobileConnection.kind !== 'relay' || mobileConnection.pairedConnection"
            variant="danger"
            size="medium"
            :loading="submitting"
            @click="disconnect(true)"
          >
            <icon-trash :size="16" aria-hidden="true" />
            <span>清除配对记录</span>
          </actionButton>
        </div>
      </section>
      <section v-else-if="view === 'confirm' && candidate" class="connectionInfo" aria-label="连接目标">
        <icon-device-desktop :size="40" aria-hidden="true" />
        <statusTag tone="primary">已识别设备</statusTag>
        <h3>{{ candidate.name }}</h3>
        <code>{{ candidate.url }}</code>
        <p v-if="candidate.shortFingerprint" class="description">
          证书核对码：<code dir="ltr">{{ candidate.shortFingerprint }}</code>（应与对方屏幕显示一致）
        </p>
        <p class="description">配对连接成功后将优先使用此连接，允许使用自定义模型与已登录账号模型。</p>
        <inlineAlert v-if="candidateVersionWarning" :title="candidateVersionWarning" type="warning" showIcon />
        <div class="connectionActions">
          <actionButton variant="ink" size="medium" :loading="submitting" @click="connect">连接这个设备</actionButton>
          <actionButton variant="secondary" size="medium" :disabled="submitting" @click="scanAgain">重新扫描</actionButton>
        </div>
      </section>
      <section v-else-if="view === 'account'" class="accountDevicesPanel" aria-label="账号接力">
        <div v-if="savedPairedConnection && mobileConnection.mode !== 'remote'" class="deviceCard" role="region" aria-label="已保存的配对连接">
          <div class="deviceMain">
            <div class="deviceTitle">
              <icon-device-desktop :size="20" aria-hidden="true" />
              <strong>{{ savedPairedConnection.name }}</strong>
              <statusTag size="small" tone="success">{{ savedPairedConnection.isPublic ? '公网配对' : '内网配对' }}</statusTag>
            </div>
            <span class="deviceMeta" dir="ltr">{{ savedPairedConnection.url }} · 允许自定义模型 + 账号模型</span>
            <span v-if="savedPairedConnection.shortFingerprint" class="deviceMeta" dir="ltr">证书核对码：{{ savedPairedConnection.shortFingerprint }}</span>
          </div>
          <actionButton variant="ink" size="medium" compactTouch :loading="submitting" @click="reconnectSavedDirect">恢复配对</actionButton>
        </div>
        <template v-if="accountState.signedIn">
          <div class="accountStatusBar">
            <span class="accountBadge">
              <img v-if="avatarUrl" class="accountBadgeImg" :src="avatarUrl" alt="" @error="clearBrokenAccountAvatar(avatarUrl)" />
              <template v-else>{{ accountInitial }}</template>
            </span>
            <div class="accountSummary">
              <strong>{{ accountState.user?.displayName || accountState.user?.username || '已登录账号' }}</strong>
              <span ref="accountNote" class="accountNote" :class="{ sliding: accountNoteShift > 0 }" :style="accountNoteStyle">
                <span>{{ accountState.user?.email || '账号接力仅限使用站点模型；若同时配置配对连接则默认优先走配对连接' }}</span>
              </span>
            </div>
            <actionButton size="medium" iconOnly compactTouch :loading="loadingDevices" :disabled="submitting" aria-label="刷新已登录设备" @click="loadAccountDevices">
              <icon-refresh :size="16" aria-hidden="true" />
            </actionButton>
          </div>
          <div v-if="accountState.devices.length || (!isMobile && accountState.selfDevice) || (accountState.clients?.length ?? 0) > 0" class="deviceList" role="list">
            <div v-if="!isMobile && accountState.selfDevice" class="deviceCard" role="listitem">
              <div class="deviceMain">
                <div class="deviceTitle">
                  <icon-device-desktop :size="20" aria-hidden="true" />
                  <strong>{{ accountState.selfDevice.name }}</strong>
                  <statusTag size="small" tone="primary">本机</statusTag>
                  <statusTag v-if="accountState.selfDevice.primary" size="small" tone="warning">主工作区</statusTag>
                  <statusTag size="small" :tone="accountState.selfDevice.online ? 'success' : 'info'">{{ accountState.selfDevice.online ? '接力就绪' : '待连接' }}</statusTag>
                </div>
                <span class="deviceMeta">
                  v{{ accountState.selfDevice.appVersion || mobileConnection.appVersion || '未知' }}{{ accountState.selfDevice.lanAddresses?.length ? ` · 内网接力 ${accountState.selfDevice.lanAddresses[0]}` : '' }} · 可供手机与其他电脑接力
                </span>
                <span v-if="accountState.selfDevice.primaryDirectory" class="deviceMeta" dir="ltr">主工作区：{{ accountState.selfDevice.primaryDirectory }}</span>
              </div>
              <statusTag size="default" tone="success">当前主机</statusTag>
            </div>
            <div v-for="item in accountState.devices" :key="item.deviceId" class="deviceCard" role="listitem">
              <div class="deviceMain">
                <div class="deviceTitle">
                  <icon-device-desktop :size="20" aria-hidden="true" />
                  <strong>{{ item.name }}</strong>
                  <statusTag v-if="item.primary" size="small" tone="warning">主工作区</statusTag>
                  <statusTag size="small" :tone="item.online ? 'success' : 'info'">{{ item.online ? '在线' : '离线' }}</statusTag>
                </div>
                <span class="deviceMeta">
                  {{ item.platform }} · v{{ item.appVersion || '未知' }}{{ item.lanAddresses?.length ? ' · 内网可达' : '' }} · 仅限账号模型
                </span>
                <span v-if="item.primaryDirectory" class="deviceMeta" dir="ltr">{{ item.primaryDirectory }}</span>
                <p v-if="getDeviceVersionWarning(mobileConnection.appVersion, item.appVersion)" class="deviceWarning">
                  {{ getDeviceVersionWarning(mobileConnection.appVersion, item.appVersion) }}
                </p>
              </div>
              <actionButton
                variant="ink"
                size="medium"
                compactTouch
                :loading="submitting && connectingDeviceId === item.deviceId"
                :disabled="submitting || !item.online || isCurrentRelayDevice(item.deviceId)"
                @click="connectAccountDevice(item)"
              >
                {{ isCurrentRelayDevice(item.deviceId) ? '已连接' : item.primary ? '同步主工作区' : '接力连接' }}
              </actionButton>
            </div>
            <div v-for="client in accountState.clients ?? []" :key="`client-${client.id}`" class="deviceCard" role="listitem">
              <div class="deviceMain">
                <div class="deviceTitle">
                  <icon-devices :size="20" aria-hidden="true" />
                  <strong>{{ client.name }}</strong>
                  <statusTag size="small" :tone="client.online ? 'success' : 'info'">{{ client.online ? '在线' : '离线' }}</statusTag>
                </div>
                <span class="deviceMeta">
                  {{ client.platform === 'mobile' ? '移动端' : client.platform }} · v{{ client.appVersion || '未知' }}
                  <template v-if="client.connectedDeviceId === accountState.localDeviceId">
                    · {{ client.transport === 'lan' ? '已通过内网接力连接本机' : '已通过云端接力连接本机' }}
                  </template>
                  <template v-else-if="client.connectedDeviceName">
                    · 已接力连接 {{ client.connectedDeviceName }}
                  </template>
                  <template v-else>
                    · 同账号已登录客户端
                  </template>
                </span>
              </div>
              <statusTag size="default" :tone="client.connectedDeviceId === accountState.localDeviceId ? 'success' : 'info'">
                {{ client.connectedDeviceId === accountState.localDeviceId ? '已连接本机' : '同账号设备' }}
              </statusTag>
            </div>
          </div>
          <div v-else class="emptyDevices">
            <icon-device-desktop :size="36" aria-hidden="true" />
            <p class="description">暂未发现同一账号下的在线设备。请在桌面端或服务器后端登录同一账号（支持 Coda、AITREEZ、XPeach），或使用内 / 公网扫码与配对码连接。</p>
            <actionButton variant="secondary" size="medium" compactTouch :loading="loadingDevices" :disabled="submitting" @click="loadAccountDevices">刷新设备列表</actionButton>
          </div>
          <actionButton v-if="mobileConnection.mode === 'remote'" size="medium" compactTouch :disabled="submitting" @click="showCurrent">返回当前连接</actionButton>
        </template>
        <div v-else class="connectionInfo">
          <icon-user :size="40" aria-hidden="true" />
          <h3>尚未登录账号</h3>
          <p class="description">有账号登录态时默认使用接力（仅限使用站点模型）；无登录态时可配置内 / 公网配对连接并使用自定义模型。若同时有登录态与配对连接，默认优先走配对连接。</p>
          <div class="connectionActions">
            <actionButton v-if="canOpenAccount" variant="ink" size="medium" :disabled="submitting" @click="openAccountLogin">前往登录账号</actionButton>
            <actionButton variant="secondary" size="medium" :disabled="submitting" @click="scanAgain">使用内 / 公网配对连接</actionButton>
          </div>
        </div>
      </section>
      <section v-else-if="view === 'manual'" class="manualPanel" aria-label="配对码连接">
        <p class="description">内 / 公网配对连接：在对方“设置 → 设备互联”中开启配对（可选同一 Wi-Fi 或公网 HTTPS），允许使用自定义模型（已登录时亦可同时使用账号模型）。</p>
        <p class="description">配对过程会校验对方证书；连接成功后显示的证书核对码应与对方屏幕一致。</p>
        <form @submit.prevent="connectManually">
          <formField label="服务器地址（局域网 IP:端口 或 公网 HTTPS 地址）">
            <textInput v-model="manualUrl" size="large" :disabled="submitting" placeholder="192.168.1.10:43123 或 https://example.com" inputmode="url" autocomplete="off" autocapitalize="none" :spellcheck="false" aria-label="服务器地址" />
          </formField>
          <formField label="12 位配对码">
            <textInput v-model="manualCode" size="large" :disabled="submitting" placeholder="1234 5678 9012" inputmode="numeric" autocomplete="off" :maxlength="14" aria-label="12 位配对码" />
          </formField>
          <div class="manualActions">
            <actionButton variant="ink" size="medium" nativeType="submit" :loading="submitting" :disabled="loading || submitting">连接</actionButton>
            <actionButton v-if="mobileConnection.mode === 'remote'" size="medium" :disabled="submitting" @click="showCurrent">返回当前连接</actionButton>
          </div>
        </form>
      </section>
      <section v-else class="scanPanel" aria-label="扫描二维码">
        <div class="scanInfo">
          <h3>扫描内 / 公网配对二维码</h3>
          <p class="description">在对方“设置 → 设备互联”中开启配对（支持同一 Wi-Fi 或公网 HTTPS），配对后允许使用自定义模型。</p>
        </div>
        <div class="scannerView">
          <video v-show="scanning" ref="video" autoplay muted playsinline aria-label="扫码摄像头预览" />
          <svg class="scannerFrame" viewBox="0 0 200 200" fill="none" aria-hidden="true"><path d="M1 25V1H25M175 1H199V25M199 175V199H175M25 199H1V175" stroke="currentColor" stroke-width="2" stroke-linecap="round" /></svg>
          <div v-if="!scanning" class="scannerHint">
            <icon-qrcode :size="40" aria-hidden="true" />
            <span role="status">{{ starting ? '正在开启摄像头…' : cameraError || '将二维码放入框内' }}</span>
            <actionButton variant="ink" size="medium" compactTouch :loading="starting" :disabled="loading || submitting" @click="startCamera">
              <icon-camera v-if="!starting" :size="16" aria-hidden="true" />
              <span>开启摄像头</span>
            </actionButton>
          </div>
        </div>
        <div class="scanActions">
          <actionButton variant="secondary" size="medium" :loading="readingImage" :disabled="loading || submitting" @click="imageInput?.click()">
            <icon-photo v-if="!readingImage" :size="16" aria-hidden="true" />
            <span>{{ isDesktop ? '选择二维码图片' : '从相册选择' }}</span>
          </actionButton>
          <input ref="imageInput" class="imageInput" type="file" accept="image/*" @change="readImage" />
          <actionButton v-if="mobileConnection.mode === 'remote'" size="medium" :disabled="submitting" @click="showCurrent">返回当前连接</actionButton>
        </div>
      </section>
      <inlineAlert v-if="error" :title="error" type="error" showIcon />
      <p v-if="restarting" class="description" role="status">正在切换连接…</p>
      </div>
    </div>
  </modalDialog>
</template>

<script setup lang="ts">
import axios from "axios";
import jsQR from "jsqr";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconCamera, IconPhoto, IconQrcode, IconDeviceDesktop, IconDevices, IconKeyboard, IconRefresh, IconTrash, IconUser } from "@tabler/icons-vue";
import {
  changeDeviceConnection,
  deviceConnectionSupported,
  fetchAccountDevices,
  getDeviceVersionWarning,
  mobileConnection,
  mobileConnectionLabel,
  mobileConnectionVersionWarning,
  refreshMobileConnection,
  type AccountDevicesResponse,
  type AccountRelayDevice,
} from "@/lib/mobile";
import { clearBrokenAccountAvatar, useAccountAvatar } from "@/lib/accountAvatar";
import { hostCapabilities } from "@/lib/host";
import { isDesktop, isMobile } from "@/lib/platform";
import actionButton from "@/components/ui/actionButton.vue";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import segmentedRadio from "@/components/ui/segmentedRadio.vue";
import statusTag from "@/components/ui/statusTag.vue";
import textInput from "@/components/ui/textInput.vue";

type Candidate = { name: string; url: string; qrCode: string; shortFingerprint?: string; appVersion?: string };

const emit = defineEmits<{ openAccount: [] }>();
const visible = defineModel<boolean>({ default: false });
const view = ref<"account" | "scan" | "manual" | "confirm" | "current">("account");
const connectionModes = [
  { label: "账号接力", value: "account", icon: IconDeviceDesktop },
  { label: "扫码配对", value: "scan", icon: IconQrcode },
  { label: "配对码连接", value: "manual", icon: IconKeyboard },
] as const;
const choosingConnection = computed(() => deviceConnectionSupported.value && (view.value === "account" || view.value === "scan" || view.value === "manual"));
const accountState = ref<AccountDevicesResponse>({ signedIn: false, tenant: null, devices: [] });
const savedPairedConnection = computed(() => mobileConnection.value.pairedConnection ?? accountState.value.pairedConnection ?? null);
const loadingDevices = ref(false);
const connectingDeviceId = ref("");
const canOpenAccount = computed(() => hostCapabilities.desktopAccount);
const avatarUrl = useAccountAvatar();

// 账号行说明超出宽度时左右往返滑动，两端停顿后再折返，保证完整可读。
const accountNote = ref<HTMLElement>();
const accountNoteShift = ref(0);
const accountNoteStyle = computed(() => accountNoteShift.value > 0
  ? { "--noteShift": `-${accountNoteShift.value}px`, "--noteDuration": `${(2.4 + accountNoteShift.value / 32).toFixed(2)}s` }
  : undefined);
watch(accountNote, (element, _previous, onCleanup) => {
  const inner = element?.firstElementChild;
  if (!element || !(inner instanceof HTMLElement)) {
    accountNoteShift.value = 0;
    return;
  }
  const measure = () => { accountNoteShift.value = Math.max(0, Math.ceil(inner.scrollWidth - element.clientWidth)); };
  const observer = new ResizeObserver(measure);
  observer.observe(element);
  observer.observe(inner);
  measure();
  onCleanup(() => observer.disconnect());
}, { flush: "post" });
const accountInitial = computed(() => [...(accountState.value.user?.displayName || accountState.value.user?.username || "C")][0]);
const manualUrl = ref("");
const manualCode = ref("");
const candidate = ref<Candidate>();
const candidateVersionWarning = computed(() => candidate.value ? getDeviceVersionWarning(mobileConnection.value.appVersion, candidate.value.appVersion) : "");
const video = ref<HTMLVideoElement>();
const imageInput = ref<HTMLInputElement>();
const loading = ref(false);
const starting = ref(false);
const scanning = ref(false);
const readingImage = ref(false);
const submitting = ref(false);
const restarting = ref(false);
const error = ref("");
const cameraError = ref("");
const canvas = document.createElement("canvas");
const context = canvas.getContext("2d", { willReadFrequently: true });
let stream: MediaStream | undefined;
let timer: ReturnType<typeof setTimeout> | undefined;
let cameraRun = 0;
let dialogRun = 0;

function errorMessage(cause: unknown) {
  return axios.isAxiosError<{ message?: string }>(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "操作失败，请重试";
}

function stopCamera() {
  cameraRun++;
  clearTimeout(timer);
  stream?.getTracks().forEach(track => track.stop());
  stream = undefined;
  if (video.value) video.value.srcObject = null;
  starting.value = scanning.value = false;
}

function decodeImage(source: CanvasImageSource, width: number, height: number) {
  if (!context || !width || !height) return null;
  const scale = Math.min(1, 960 / Math.max(width, height));
  canvas.width = Math.max(1, Math.round(width * scale));
  canvas.height = Math.max(1, Math.round(height * scale));
  context.drawImage(source, 0, 0, canvas.width, canvas.height);
  const image = context.getImageData(0, 0, canvas.width, canvas.height);
  return jsQR(image.data, image.width, image.height)?.data ?? null;
}

function formatShortFingerprint(value: unknown) {
  if (typeof value !== "string") return "";
  const normalized = value.replaceAll(":", "").trim().toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(normalized)) return "";
  const upper = normalized.slice(0, 16).toUpperCase();
  return `${upper.slice(0, 4)}-${upper.slice(4, 8)}-${upper.slice(8, 12)}-${upper.slice(12, 16)}`;
}

function recognize(qrCode: string) {
  try {
    if (qrCode.length > 4096) throw new Error("请扫描 Coda Bot 的设备互联二维码");
    const value = JSON.parse(qrCode);
    if (!value || value.type !== "codaMobile" || typeof value.name !== "string" || !value.name.trim()
      || typeof value.url !== "string" || typeof value.code !== "string" || !/^[\w-]{32,256}$/.test(value.code)) {
      throw new Error("请扫描 Coda Bot 的设备互联二维码");
    }
    if (value.version !== 2) throw new Error("二维码版本过旧，请把两端升级到同一版本后重新生成二维码");
    const shortFingerprint = formatShortFingerprint(value.fingerprint);
    if (!shortFingerprint) throw new Error("二维码缺少证书指纹，请重新生成");
    const url = normalizeConnectionUrl(value.url);
    stopCamera();
    error.value = "";
    candidate.value = { name: value.name.slice(0, 128), url, qrCode, shortFingerprint, appVersion: typeof value.appVersion === "string" && /^[\w.+-]{1,64}$/.test(value.appVersion) ? value.appVersion : undefined };
    view.value = "confirm";
    return true;
  } catch (cause) {
    error.value = cause instanceof SyntaxError ? "请扫描 Coda Bot 的设备互联二维码" : errorMessage(cause);
    return false;
  }
}

function normalizeConnectionUrl(value: string) {
  try {
    const address = value.trim();
    const hasScheme = /^[a-z][a-z\d+.-]*:\/\//i.test(address);
    const url = new URL(hasScheme ? address : `https://${address}`);
    if (url.protocol === "http:") throw new Error();
    if (url.protocol !== "https:" || url.username || url.password || url.pathname !== "/" || url.search || url.hash) throw new Error();
    return url.origin;
  } catch {
    throw new Error("请输入局域网或公网 HTTPS 地址，不能包含路径、账号或参数；旧版明文连接请重新生成配对码");
  }
}

async function startCamera() {
  if (!visible.value || !deviceConnectionSupported.value || view.value !== "scan" || submitting.value || starting.value || document.hidden) return;
  stopCamera();
  const run = cameraRun;
  starting.value = true;
  error.value = "";
  cameraError.value = "";
  try {
    if (!navigator.mediaDevices?.getUserMedia) throw new Error("当前环境无法使用摄像头，请选择二维码图片或手动输入");
    const media = await navigator.mediaDevices.getUserMedia({ audio: false, video: { facingMode: { ideal: "environment" } } });
    if (run !== cameraRun || !visible.value || document.hidden) {
      media.getTracks().forEach(track => track.stop());
      return;
    }
    stream = media;
    scanning.value = true;
    await nextTick();
    if (run !== cameraRun) return;
    if (!video.value) throw new Error("无法开启扫码预览，请重试");
    video.value.srcObject = media;
    await video.value.play();
    if (run !== cameraRun) return;
    const scanFrame = () => {
      if (run !== cameraRun || !visible.value || document.hidden) return;
      try {
        const source = video.value;
        const result = source && source.readyState >= 2 ? decodeImage(source, source.videoWidth, source.videoHeight) : null;
        if (result && recognize(result)) return;
        timer = setTimeout(scanFrame, 200);
      } catch (cause) {
        stopCamera();
        error.value = errorMessage(cause);
      }
    };
    scanFrame();
  } catch (cause) {
    if (run !== cameraRun) return;
    stopCamera();
    cameraError.value = cause instanceof DOMException && ["NotAllowedError", "PermissionDeniedError"].includes(cause.name)
      ? "请允许摄像头访问，或选择二维码图片"
      : "暂时无法开启摄像头，可选择二维码图片";
  } finally {
    if (run === cameraRun) starting.value = false;
  }
}

function showAccount() {
  stopCamera();
  dialogRun++;
  loading.value = false;
  candidate.value = undefined;
  view.value = "account";
  error.value = "";
  void loadAccountDevices();
}

function chooseOtherDevice() {
  showAccount();
}

function onModeChange(value: string | number | boolean) {
  if (value === "account") showAccount();
  else if (value === "manual") showManual();
  else scanAgain();
}

function isCurrentRelayDevice(deviceId: string) {
  return mobileConnection.value.mode === "remote" && mobileConnection.value.deviceId === deviceId;
}

function openAccountLogin() {
  visible.value = false;
  emit("openAccount");
}

async function loadAccountDevices() {
  if (!deviceConnectionSupported.value || loadingDevices.value) return;
  loadingDevices.value = true;
  try {
    const result = await fetchAccountDevices();
    accountState.value = result;
    if (result.error && view.value === "account") {
      error.value = result.error;
    }
  } catch (cause) {
    if (view.value === "account") error.value = errorMessage(cause);
  } finally {
    loadingDevices.value = false;
  }
}

async function connectAccountDevice(device: AccountRelayDevice) {
  if (submitting.value || !device.online) return;
  connectingDeviceId.value = device.deviceId;
  try {
    await changeConnection("connect", { deviceId: device.deviceId });
  } finally {
    if (!restarting.value) connectingDeviceId.value = "";
  }
}

function scanAgain() {
  dialogRun++;
  loading.value = false;
  candidate.value = undefined;
  view.value = "scan";
  error.value = "";
  void startCamera();
}

function showManual() {
  stopCamera();
  dialogRun++;
  loading.value = false;
  candidate.value = undefined;
  view.value = "manual";
  error.value = "";
}

function showCurrent() {
  stopCamera();
  dialogRun++;
  loading.value = false;
  candidate.value = undefined;
  view.value = "current";
  error.value = "";
}

async function readImage(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || submitting.value) return;
  stopCamera();
  const run = cameraRun;
  readingImage.value = true;
  error.value = "";
  const url = URL.createObjectURL(file);
  try {
    const image = new Image();
    await new Promise<void>((resolve, reject) => {
      image.onload = () => resolve();
      image.onerror = () => reject(new Error("无法读取图片，请选择包含二维码的图片"));
      image.src = url;
    });
    if (!visible.value || run !== cameraRun) return;
    const result = decodeImage(image, image.naturalWidth, image.naturalHeight);
    if (result) recognize(result);
    else error.value = "图片中未识别到二维码，请选择更清晰的图片";
  } catch (cause) {
    if (visible.value && run === cameraRun) error.value = errorMessage(cause);
  } finally {
    URL.revokeObjectURL(url);
    readingImage.value = false;
  }
}

async function connect() {
  if (!candidate.value || submitting.value) return;
  await changeConnection("connect", { qrCode: candidate.value.qrCode });
}

async function disconnect(clearSavedDirect = false) {
  await changeConnection("disconnect", clearSavedDirect ? { clearSavedDirect: true } : undefined);
}

async function reconnectSavedDirect() {
  await changeConnection("connect", { useSavedDirect: true });
}

async function connectManually() {
  if (submitting.value) return;
  error.value = "";
  try {
    const url = normalizeConnectionUrl(manualUrl.value);
    const code = manualCode.value.replace(/[\s-]/g, "");
    if (!/^\d{12}$/.test(code)) {
      throw new Error("请输入对方显示的 12 位数字配对码");
    }
    await changeConnection("connect", { url, code });
  } catch (cause) {
    error.value = errorMessage(cause);
  }
}

async function changeConnection(
  action: "connect" | "disconnect",
  body?:
    | { qrCode: string }
    | { url: string; code: string }
    | { deviceId: string }
    | { useSavedDirect: boolean }
    | { clearSavedDirect: boolean },
) {
  if (submitting.value) return;
  stopCamera();
  submitting.value = true;
  error.value = "";
  try {
    await changeDeviceConnection(action, body);
    restarting.value = true;
  } catch (cause) {
    error.value = errorMessage(cause);
    submitting.value = false;
  }
}

watch(visible, async open => {
  stopCamera();
  const run = ++dialogRun;
  if (!open) return;
  candidate.value = undefined;
  view.value = mobileConnection.value.mode === "remote" ? "current" : "account";
  error.value = "";
  connectingDeviceId.value = "";
  restarting.value = submitting.value = false;
  loading.value = true;
  try {
    const [connection, devicesResult] = await Promise.all([
      refreshMobileConnection(),
      fetchAccountDevices().catch((): AccountDevicesResponse => ({ signedIn: false, tenant: null, devices: [] })),
    ]);
    if (!visible.value || run !== dialogRun) return;
    accountState.value = devicesResult;
    if (connection.mode === "remote") {
      view.value = "current";
    } else if (devicesResult.signedIn) {
      view.value = "account";
    } else {
      view.value = "account";
    }
  } catch (cause) {
    if (visible.value && run === dialogRun) error.value = errorMessage(cause);
  } finally {
    if (run === dialogRun) loading.value = false;
  }
}, { immediate: true });

function visibilityChanged() {
  if (document.hidden) stopCamera();
}

onMounted(() => {
  document.addEventListener("visibilitychange", visibilityChanged);
});
onBeforeUnmount(() => {
  stopCamera();
  dialogRun++;
  document.removeEventListener("visibilitychange", visibilityChanged);
});
</script>

<style lang="scss" scoped>
:global(.deviceConnectOverlay) { scrollbar-width: none; }
:global(.deviceConnectOverlay::-webkit-scrollbar) { display: none; }

.mobileConnect {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  min-height: 0;

  &, .connectionBody {
    scrollbar-width: none;
    &::-webkit-scrollbar { display: none; }
  }

  .inputModes {
    flex-shrink: 0;

    .modeOption { display: inline-flex; align-items: center; justify-content: center; gap: var(--uiSpace6); min-width: 0; }
  }

  .connectionBody {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace16);
    min-height: 0;

    > section { flex-shrink: 0; }
    .description { margin: 0; color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }

    .manualPanel {
      display: grid;
      gap: var(--uiSpace16);

      .manualActions {
        display: flex;
        flex-direction: column;
        align-items: stretch;
        gap: var(--uiSpace8);
        margin-top: var(--uiSpace12);
        .actionButton { width: 100%; height: 40px; }
      }
    }

    .accountDevicesPanel {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);

      .accountStatusBar {
        display: flex;
        align-items: center;
        gap: var(--uiSpace12);
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);

        .accountBadge {
          display: grid;
          place-items: center;
          flex-shrink: 0;
          width: 36px;
          height: 36px;
          overflow: hidden;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandFill);
          color: var(--uiTextOnBrand);
          font-weight: 600;

          .accountBadgeImg {
            display: block;
            width: 100%;
            height: 100%;
            object-fit: cover;
          }
        }

        .accountSummary {
          display: flex;
          flex: 1;
          flex-direction: column;
          gap: 2px;
          min-width: 0;
          strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--uiFontBody); font-weight: 600; }
          .accountNote {
            overflow: hidden;
            white-space: nowrap;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);

            > span { display: inline-block; }

            &.sliding > span {
              animation: accountNoteSlide var(--noteDuration) var(--uiEaseStandard) infinite alternate;
              will-change: transform;
            }

            @media (prefers-reduced-motion: reduce) {
              white-space: normal;
              &.sliding > span { animation: none; }
            }
          }
        }
      }

      .deviceList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace8);
        max-height: 260px;
        overflow-y: auto;

        .deviceCard {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace12);
          padding: var(--uiSpace12);
          border-radius: var(--uiRadiusMd);
          background: var(--uiBgElevated);
          box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);

          .deviceMain {
            display: flex;
            flex: 1;
            flex-direction: column;
            gap: var(--uiSpace4);
            min-width: 0;

            .deviceTitle {
              display: flex;
              align-items: center;
              gap: var(--uiSpace6);
              min-width: 0;
              strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--uiFontBody); font-weight: 600; }
            }

            .deviceMeta {
              color: var(--uiTextTertiary);
              font-size: var(--uiFontLabel);
            }

            .deviceWarning {
              margin: 0;
              color: var(--uiWarningText);
              font-size: var(--uiFontLabel);
              line-height: var(--uiLineLabel);
            }
          }
        }
      }

      .emptyDevices {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--uiSpace12);
        padding: var(--uiSpace16) var(--uiSpace8);
        color: var(--uiTextSecondary);
        text-align: center;
      }
    }

    .connectionInfo {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--uiSpace12);
      padding: var(--uiSpace8) 0;
      text-align: center;

      h3 { margin: 0; font-size: var(--uiFontHeading); line-height: var(--uiLineHeading); }
      code { max-width: 100%; overflow-wrap: anywhere; color: var(--uiTextPrimary); user-select: text; }
      .connectionActions {
        display: flex;
        flex-direction: column;
        align-items: stretch;
        gap: var(--uiSpace8);
        width: 100%;
        margin-top: var(--uiSpace4);
        .actionButton { width: 100%; height: 40px; }
      }
    }

    .scanPanel {
      display: grid;
      grid-template-areas: "info" "scanner" "actions";
      justify-items: center;
      gap: var(--uiSpace16);

      .scanInfo {
        grid-area: info;
        text-align: center;
        h3 { margin: 0 0 var(--uiSpace6); color: var(--uiTextPrimary); font-size: var(--uiFontBody); font-weight: 500; }
      }

      .scannerView {
        grid-area: scanner;
        position: relative;
        width: 216px;
        max-width: 100%;
        aspect-ratio: 1;
        overflow: hidden;
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);

        video { display: block; width: 100%; height: 100%; object-fit: cover; }
        .scannerFrame { position: absolute; inset: 14px; width: calc(100% - 28px); height: calc(100% - 28px); color: var(--uiBrand); pointer-events: none; }
        .scannerHint {
          position: absolute;
          inset: 0;
          display: flex;
          flex-direction: column;
          align-items: center;
          justify-content: center;
          gap: var(--uiSpace12);
          padding: var(--uiSpace24);
          color: var(--uiTextSecondary);
          text-align: center;
          span { font-size: var(--uiFontLabel); line-height: var(--uiLineLabel); }
        }
      }

      .scanActions {
        grid-area: actions;
        display: flex;
        flex-direction: column;
        align-items: stretch;
        gap: var(--uiSpace8);
        width: 100%;
        .actionButton { width: 100%; height: 40px; }
        .imageInput { display: none; }
      }
    }
  }
}

@keyframes accountNoteSlide {
  0%, 18% { transform: translateX(0); }
  82%, 100% { transform: translateX(var(--noteShift)); }
}
</style>
