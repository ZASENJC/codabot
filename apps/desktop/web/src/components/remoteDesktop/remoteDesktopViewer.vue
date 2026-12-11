<template>
  <teleport to="body">
    <div
      ref="viewerRootRef"
      class="remoteDesktopViewer"
      :style="{ zIndex: overlayZIndex }"
      role="dialog"
      aria-modal="true"
      aria-label="远程桌面查看器"
    >
      <!-- Linux 桌面回退卡片：不创建 WebKitGTK RTCPeerConnection -->
      <div v-if="isLinuxDesktop" class="stateBackdrop">
        <div class="stateCard">
          <span class="dialogBadge" data-tone="info">
            <icon-device-desktop aria-hidden="true" />
          </span>
          <h2 class="stateTitle">在系统浏览器中查看远程桌面</h2>
          <p class="stateDesc">
            在系统浏览器登录同一账号，打开「接力」并选择「{{ target.hostName }}」，进入后点击「远程桌面」。
          </p>
          <div class="stateActions">
            <actionButton variant="ink" size="large" compactTouch @click="openBrowserRelay">
              <icon-external-link :size="18" aria-hidden="true" />
              <span>在系统浏览器中打开</span>
            </actionButton>
            <actionButton variant="secondary" size="large" compactTouch @click="handleClose">
              <span>关闭</span>
            </actionButton>
          </div>
        </div>
      </div>

      <!-- 正常查看器界面 -->
      <template v-else>
        <!-- 顶部可收起工具栏 -->
        <div class="toolbarDock" :class="{ collapsed: toolbarCollapsed }">
          <button
            v-if="toolbarCollapsed"
            type="button"
            class="toolbarRestorePill"
            aria-label="展开远程桌面工具栏"
            @click="toolbarCollapsed = false"
          >
            <span class="statusDot" :class="statusTone" aria-hidden="true" />
            <span class="restoreLabel">{{ target.hostName }} · {{ modeDisplayLabel }}</span>
            <icon-chevron-down :size="14" aria-hidden="true" />
          </button>

          <header v-else class="viewerToolbar" role="toolbar" aria-label="远程桌面操作栏">
            <div class="toolbarLeft">
              <span class="statusDot" :class="statusTone" aria-hidden="true" />
              <span class="hostTitle">{{ target.hostName }}</span>
              <span class="modeBadge" :class="{ control: sessionMode === 'control' && !hostPausedControl }">{{ modeDisplayLabel }}</span>
              <span class="statusText">{{ statusText }}</span>
            </div>

            <div class="toolbarActions">
              <tooltipHint :content="modeSwitchHint" placement="bottom">
                <actionButton
                  size="small"
                  compactTouch
                  :variant="sessionMode === 'control' && !hostPausedControl ? 'tonal' : 'ghost'"
                  :disabled="phase !== 'connected' || !controlAllowed || hostPausedControl"
                  @click="toggleSessionMode"
                >
                  <icon-mouse v-if="sessionMode === 'control' && !hostPausedControl" :size="15" aria-hidden="true" />
                  <icon-eye v-else :size="15" aria-hidden="true" />
                  <span class="actionLabel">{{ sessionMode === "control" && !hostPausedControl ? "控制中" : "仅查看" }}</span>
                </actionButton>
              </tooltipHint>

              <div v-if="phase === 'connected' && videoReady && sessionMode === 'control' && !hostPausedControl" class="toolbarPopoverAnchor">
                <tooltipHint content="发送系统快捷键与释放按键" placement="bottom">
                  <actionButton
                    size="small"
                    compactTouch
                    :variant="quickMenuOpen ? 'tonal' : 'ghost'"
                    :aria-pressed="quickMenuOpen"
                    @click="toggleQuickMenu"
                  >
                    <icon-keyboard :size="15" aria-hidden="true" />
                    <span class="actionLabel">快捷键</span>
                  </actionButton>
                </tooltipHint>

                <div v-if="quickMenuOpen" class="toolbarMenu" role="menu" aria-label="常用系统快捷键">
                  <button
                    v-for="shortcut in hostShortcuts"
                    :key="shortcut.label"
                    type="button"
                    class="toolbarMenuItem"
                    role="menuitem"
                    @click="triggerShortcut(shortcut.codes)"
                  >
                    <span>{{ shortcut.label }}</span>
                  </button>
                  <button type="button" class="toolbarMenuItem" role="menuitem" @click="triggerReleaseAll">
                    <span>释放全部按下键（防卡键）</span>
                  </button>
                  <p v-if="hostPlatform === 'windows'" class="toolbarMenuHint">普通权限宿主机无法向管理员权限窗口及 UAC/锁屏桌面注入输入。</p>
                </div>
              </div>

              <div v-if="phase === 'connected' && videoReady && sessionMode === 'control' && !hostPausedControl" class="toolbarPopoverAnchor">
                <tooltipHint content="发送中文输入法或长文本" placement="bottom">
                  <actionButton
                    size="small"
                    compactTouch
                    :variant="textPopoverOpen ? 'tonal' : 'ghost'"
                    :aria-pressed="textPopoverOpen"
                    @click="toggleTextPopover"
                  >
                    <icon-send :size="15" aria-hidden="true" />
                    <span class="actionLabel">文本输入</span>
                  </actionButton>
                </tooltipHint>

                <div v-if="textPopoverOpen" class="toolbarPopover">
                  <div class="textInjectRow">
                    <textInput
                      v-model="textToInject"
                      size="small"
                      placeholder="输入文本并发送到宿主机"
                      aria-label="待发送远程文本"
                      @keydown.enter.prevent="submitInjectText"
                    />
                    <actionButton size="small" variant="ink" compactTouch :disabled="!textToInject" @click="submitInjectText">
                      <span>发送</span>
                    </actionButton>
                  </div>
                  <p v-if="hostPlatform === 'linux'" class="toolbarMenuHint">仅支持宿主机当前键盘布局可直接输入的字符。中文请使用宿主机输入法。</p>
                  <p v-else class="toolbarMenuHint">逐段以 Unicode 输入宿主机当前焦点窗口，适合中文输入法上屏与粘贴文本。</p>
                </div>
              </div>

              <div v-if="displayChoices.length || virtualAllowed" class="toolbarPopoverAnchor" @keydown.esc="screenMenuOpen = false">
                <actionButton
                  size="small"
                  compactTouch
                  :variant="screenMenuOpen ? 'tonal' : 'ghost'"
                  :aria-expanded="screenMenuOpen"
                  :disabled="phase !== 'connected' || switchingScreen"
                  aria-label="选择显示器"
                  @click="toggleScreens"
                >
                  <icon-device-desktop :size="15" aria-hidden="true" />
                  <span class="actionLabel">显示器</span>
                </actionButton>
                <div v-if="screenMenuOpen" class="toolbarMenu screenMenu" role="group" aria-label="宿主机显示器">
                  <button
                    v-for="screen in displayChoices"
                    :key="screen.id"
                    class="toolbarMenuItem"
                    type="button"
                    :disabled="screen.id === selectedScreen"
                    @click="selectScreen(screen.id)"
                  >
                    {{ screen.name }} · {{ screen.width }} × {{ screen.height }}{{ screen.id === selectedScreen ? "（当前）" : "" }}
                  </button>
                  <button
                    v-if="virtualAllowed && sessionMode === 'control' && !hostPausedControl"
                    class="toolbarMenuItem"
                    type="button"
                    @click="selectScreen('virtual')"
                  >使用会话虚拟屏幕</button>
                  <button v-if="stats.codec && stats.codec !== 'H.264'" class="toolbarMenuItem" type="button" @click="useH264">切换至 H.264 兼容模式</button>
                </div>
              </div>

              <tooltipHint :content="scaleMode === 'fit' ? '切换为 1:1 原始像素' : '切换为适应窗口'" placement="bottom">
                <actionButton
                  size="small"
                  compactTouch
                  :disabled="phase !== 'connected'"
                  @click="toggleScaleMode"
                >
                  <icon-aspect-ratio v-if="scaleMode === 'fit'" :size="15" aria-hidden="true" />
                  <icon-resize v-else :size="15" aria-hidden="true" />
                  <span class="actionLabel">{{ scaleMode === "fit" ? "适应窗口" : "1:1 像素" }}</span>
                </actionButton>
              </tooltipHint>

              <tooltipHint :content="isFullscreen ? '退出全屏' : '全屏显示'" placement="bottom">
                <actionButton iconOnly size="small" compactTouch :aria-label="isFullscreen ? '退出全屏' : '全屏显示'" @click="toggleFullscreen">
                  <icon-minimize v-if="isFullscreen" :size="16" aria-hidden="true" />
                  <icon-maximize v-else :size="16" aria-hidden="true" />
                </actionButton>
              </tooltipHint>

              <tooltipHint content="请求关键帧刷新画面" placement="bottom">
                <actionButton
                  iconOnly
                  size="small"
                  compactTouch
                  aria-label="请求关键帧"
                  :disabled="phase !== 'connected'"
                  @click="requestKeyframe"
                >
                  <icon-refresh :size="16" aria-hidden="true" />
                </actionButton>
              </tooltipHint>

              <tooltipHint :content="statsOpen ? '隐藏连接统计' : '显示连接统计'" placement="bottom">
                <actionButton
                  iconOnly
                  size="small"
                  compactTouch
                  :variant="statsOpen ? 'tonal' : 'ghost'"
                  :aria-pressed="statsOpen"
                  aria-label="切换连接统计浮层"
                  @click="statsOpen = !statsOpen"
                >
                  <icon-activity :size="16" aria-hidden="true" />
                </actionButton>
              </tooltipHint>

              <tooltipHint content="收起工具栏" placement="bottom">
                <actionButton iconOnly size="small" compactTouch aria-label="收起工具栏" @click="screenMenuOpen = false; toolbarCollapsed = true">
                  <icon-chevron-up :size="16" aria-hidden="true" />
                </actionButton>
              </tooltipHint>

              <actionButton variant="danger" size="small" compactTouch @click="handleUserDisconnect">
                <icon-plug-connected-x :size="15" aria-hidden="true" />
                <span>断开</span>
              </actionButton>
            </div>
          </header>
        </div>

        <!-- 视频舞台 -->
        <main
          ref="stageRef"
          tabindex="-1"
          class="videoStage"
          :class="{ pixelExact: scaleMode === 'original', cursorHidden: hideNativeCursor }"
          @scroll.passive="remoteCursor.scheduleRender()"
        >
          <video
            v-show="hasVideoTrack && (phase === 'connected' || phase === 'reconnecting')"
            ref="videoRef"
            class="remoteVideo"
            :class="{ pixelExact: scaleMode === 'original' }"
            :style="videoExactStyle"
            autoplay
            playsinline
            muted
            @playing="markVideoVisible()"
            @loadeddata="markVideoVisible()"
            @resize="videoResized"
          />
          <div ref="cursorClipRef" class="cursorClip" hidden aria-hidden="true">
            <img ref="cursorImageRef" class="remoteCursor" alt="" draggable="false" />
          </div>

          <!-- 连接中 / 核对短码 / 密码校验 / 错误 / 宿主机身份变化等状态覆层 -->
          <div v-if="phase !== 'connected' || !videoReady" class="stateBackdrop" :class="{ translucent: phase === 'reconnecting' && hasVideoTrack }">
            <!-- 宿主机指纹不一致：硬阻断警告 -->
            <div v-if="phase === 'fingerprintMismatch'" class="stateCard">
              <span class="dialogBadge" data-tone="danger">
                <icon-shield-x aria-hidden="true" />
              </span>
              <h2 class="stateTitle">宿主机身份已变化，已拒绝连接</h2>
              <p class="stateDesc">
                本次收到的宿主机证书指纹与之前固定的记录不一致。如果宿主机并未重置证书，可能存在中间人篡改或连接到了其他设备。
              </p>
              <dl class="fingerprintDiff">
                <div>
                  <dt>已固定指纹</dt>
                  <dd><code dir="ltr">{{ formatFingerprintShort(mismatchExpectedFp) }}</code></dd>
                </div>
                <div>
                  <dt>本次收到指纹</dt>
                  <dd><code dir="ltr">{{ formatFingerprintShort(mismatchReceivedFp) }}</code></dd>
                </div>
              </dl>
              <div class="stateActions">
                <actionButton variant="danger" size="large" compactTouch @click="clearPinnedAndReconnect">
                  <icon-rotate-clockwise :size="18" aria-hidden="true" />
                  <span>我知道宿主机重置了证书，清除旧记录并重新核对短码</span>
                </actionButton>
                <actionButton variant="secondary" size="large" compactTouch @click="handleClose">
                  <span>取消并关闭</span>
                </actionButton>
              </div>
            </div>

            <!-- 无人值守访问密码挑战应答（仅双向固定证书校验通过后展示） -->
            <div v-else-if="phase === 'awaitingPin'" class="stateCard">
              <span class="dialogBadge" data-tone="info">
                <icon-lock aria-hidden="true" />
              </span>
              <h2 class="stateTitle">输入宿主机无人值守密码</h2>
              <p class="stateDesc">
                已核验宿主机固定证书指纹。请输入宿主机预设的 6 到 8 位数字密码以解锁{{ sessionMode === "control" ? "远程控制" : "远程桌面" }}（密码明文绝不上传中继）。
              </p>
              <dl class="identitySummary">
                <div>
                  <dt>本端指纹</dt>
                  <dd>
                    <tooltipHint :content="localViewerFingerprint" placement="top">
                      <code dir="ltr">{{ formatFingerprintShort(localViewerFingerprint) }}</code>
                    </tooltipHint>
                  </dd>
                </div>
                <div>
                  <dt>宿主机指纹</dt>
                  <dd>
                    <tooltipHint :content="lockedHostFingerprint" placement="top">
                      <code dir="ltr">{{ formatFingerprintShort(lockedHostFingerprint) }}</code>
                    </tooltipHint>
                  </dd>
                </div>
              </dl>
              <div class="pinEntryBox">
                <textInput
                  v-model="pinInput"
                  type="password"
                  showPassword
                  inputmode="numeric"
                  :maxlength="8"
                  dir="ltr"
                  :disabled="pinSubmitting"
                  placeholder="6–8 位数字密码"
                  aria-label="无人值守访问密码"
                  @keydown.enter.prevent="submitPinProof"
                />
              </div>
              <inlineAlert
                v-if="pinErrorMessage"
                :title="
                  pinRemainingAttempts !== null && !pinErrorMessage.includes('还可尝试')
                    ? `${pinErrorMessage}（还可尝试 ${pinRemainingAttempts} 次）`
                    : pinErrorMessage
                "
                type="error"
                showIcon
              />
              <div class="stateActions">
                <actionButton
                  variant="ink"
                  size="large"
                  compactTouch
                  :loading="pinSubmitting"
                  :disabled="pinSubmitting || !isValidUnattendedPin(pinInput)"
                  @click="submitPinProof"
                >
                  <span>验证并进入桌面</span>
                </actionButton>
                <actionButton variant="secondary" size="large" compactTouch :disabled="pinSubmitting" @click="handleUserDisconnect">
                  <span>取消连接</span>
                </actionButton>
              </div>
            </div>

            <!-- 等待宿主机本机确认：醒目展示本地派生的 6 位短码 -->
            <div v-else-if="phase === 'awaitingConfirm'" class="stateCard">
              <span class="dialogBadge" data-tone="info">
                <icon-shield-lock aria-hidden="true" />
              </span>
              <h2 class="stateTitle">等待宿主机本机确认</h2>
              <p class="stateDesc">
                请在宿主机弹窗中核对以下 6 位短码并允许本次远程{{ sessionMode === "control" ? "控制" : "查看" }}（剩余 {{ confirmRemainingSeconds }} 秒）。
              </p>
              <div class="shortCodeBox">
                <span class="shortCodeCaption">本地计算的 6 位核对短码</span>
                <div class="shortCodeDigits" dir="ltr">{{ localShortCode }}</div>
              </div>
              <dl class="identitySummary">
                <div>
                  <dt>本端指纹</dt>
                  <dd>
                    <tooltipHint :content="localViewerFingerprint" placement="top">
                      <code dir="ltr">{{ formatFingerprintShort(localViewerFingerprint) }}</code>
                    </tooltipHint>
                  </dd>
                </div>
                <div>
                  <dt>宿主机指纹</dt>
                  <dd>
                    <tooltipHint :content="lockedHostFingerprint" placement="top">
                      <code dir="ltr">{{ formatFingerprintShort(lockedHostFingerprint) }}</code>
                    </tooltipHint>
                  </dd>
                </div>
              </dl>
              <inlineAlert v-if="persistenceNote" :title="persistenceNote" type="warning" showIcon />
              <inlineAlert v-if="streamTransientNotice" :title="streamTransientNotice" type="info" showIcon />
              <div class="stateActions">
                <actionButton variant="secondary" size="large" compactTouch @click="handleUserDisconnect">
                  <span>取消连接</span>
                </actionButton>
              </div>
            </div>

            <!-- 宿主机未开启远程控制 -->
            <div v-else-if="phase === 'disabled'" class="stateCard">
              <span class="dialogBadge" data-tone="warning">
                <icon-screen-share-off aria-hidden="true" />
              </span>
              <h2 class="stateTitle">宿主机未开启远程控制</h2>
              <p class="stateDesc">
                宿主机未开启远程控制，请在宿主机设置 → 设备互联 → 远程控制中开启。
              </p>
              <div class="stateActions">
                <actionButton variant="ink" size="large" compactTouch @click="retryConnection">
                  <icon-refresh :size="18" aria-hidden="true" />
                  <span>重新检查</span>
                </actionButton>
                <actionButton variant="secondary" size="large" compactTouch @click="handleClose">
                  <span>关闭</span>
                </actionButton>
              </div>
            </div>

            <!-- 宿主机不支持 -->
            <div v-else-if="phase === 'unsupported'" class="stateCard">
              <span class="dialogBadge" data-tone="warning">
                <icon-alert-triangle aria-hidden="true" />
              </span>
              <h2 class="stateTitle">当前宿主机暂不支持远程桌面</h2>
              <p class="stateDesc">{{ errorMessage || "宿主机平台缺少远程桌面所需能力。" }}</p>
              <div class="stateActions">
                <actionButton variant="secondary" size="large" compactTouch @click="handleClose">
                  <span>关闭</span>
                </actionButton>
              </div>
            </div>

            <!-- 出错 / 被拒绝 / 断开 -->
            <div v-else-if="phase === 'error'" class="stateCard">
              <span class="dialogBadge" data-tone="danger">
                <icon-alert-triangle aria-hidden="true" />
              </span>
              <h2 class="stateTitle">{{ errorTitle || "连接已结束" }}</h2>
              <p class="stateDesc">{{ errorMessage || "远程查看连接已中断，请检查网络或宿主机状态后重试。" }}</p>
              <div class="stateActions">
                <actionButton variant="ink" size="large" compactTouch @click="retryConnection">
                  <icon-refresh :size="18" aria-hidden="true" />
                  <span>重新连接</span>
                </actionButton>
                <actionButton variant="secondary" size="large" compactTouch @click="handleClose">
                  <span>关闭</span>
                </actionButton>
              </div>
            </div>

            <!-- 检查中 / 准备中 / 建连中 / 重连中 -->
            <div v-else class="stateCard compact">
              <span class="dialogBadge" data-tone="info">
                <icon-device-desktop aria-hidden="true" />
              </span>
              <h2 class="stateTitle">{{ pendingHeadline }}</h2>
              <p class="stateDesc">{{ pendingSubtext }}</p>
              <inlineAlert v-if="persistenceNote" :title="persistenceNote" type="warning" showIcon />
              <inlineAlert v-if="streamTransientNotice" :title="streamTransientNotice" type="info" showIcon />
              <div class="stateActions">
                <actionButton variant="secondary" size="medium" compactTouch @click="handleUserDisconnect">
                  <span>取消</span>
                </actionButton>
              </div>
            </div>
          </div>
        </main>

        <!-- 统计浮层 -->
        <transition name="statsFade">
          <div v-if="statsOpen" class="statsDock">
            <remoteDesktopStats :stats="stats" @close="statsOpen = false" />
          </div>
        </transition>
      </template>
    </div>
  </teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch, type CSSProperties } from "vue";
import {
  IconActivity,
  IconAlertTriangle,
  IconAspectRatio,
  IconChevronDown,
  IconChevronUp,
  IconDeviceDesktop,
  IconExternalLink,
  IconEye,
  IconKeyboard,
  IconLock,
  IconMaximize,
  IconMinimize,
  IconMouse,
  IconPlugConnectedX,
  IconRefresh,
  IconResize,
  IconRotateClockwise,
  IconScreenShareOff,
  IconSend,
  IconShieldLock,
  IconShieldX,
} from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import textInput from "@/components/ui/textInput.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import { toast } from "@/components/ui/toast";
import { acquireOverlayZIndex } from "@/lib/floating";
import { isLinuxDesktop } from "@/lib/platform";
import { computeUnattendedPinProof, isValidUnattendedPin } from "./pinCrypto";
import { createRemoteCursor } from "./remoteCursor";
import remoteDesktopStats, { type RemoteDesktopStatsData } from "./remoteDesktopStats.vue";
import {
  acquireRemoteDesktopSessionRelay,
  createRemoteDesktopSession,
  deleteRemoteDesktopSession,
  fetchRemoteDesktopStatus,
  formatFingerprintShort,
  formatMediaPathLabel,
  formatSessionModeLabel,
  getApiErrorMessage,
  postSessionCandidates,
  postSessionOffer,
  RemoteDesktopApiError,
  subscribeSessionEvents,
  type ControlIncomingMessage,
  type ControlOutgoingMessage,
  type DisplayInfo,
  type StreamInfo,
  type IceServerConfig,
  type InputOutgoingMessage,
  type PointerOutgoingMessage,
  type RelaySource,
  type RoutePolicy,
  type SessionIceCandidate,
  type SessionMode,
  type SessionStreamEvent,
} from "./remoteDesktopApi";
import { desktopVideoCodecs, supportsDesktopVideo, videoWindow, type VideoCounters } from "./videoFeedback";
import { createRemoteInput } from "./remoteInput";
import {
  closeRemoteDesktopViewer,
  openBrowserRelay,
  remoteDesktopViewerTarget,
  resolveAuthoritativeHostKey,
  updateRemoteDesktopViewerHostKey,
} from "./remoteDesktopState";
import {
  buildDefaultViewerName,
  clearPinnedHostFingerprint,
  deriveShortCode,
  extractSdpFingerprint,
  getOrCreateViewerIdentity,
  getPinnedHostFingerprint,
  normalizeFingerprint,
  pinHostFingerprint,
} from "./viewerIdentity";

type ViewerPhase =
  | "checking"
  | "disabled"
  | "unsupported"
  | "preparing"
  | "awaitingConfirm"
  | "awaitingPin"
  | "connecting"
  | "connected"
  | "reconnecting"
  | "fingerprintMismatch"
  | "error";

type VideoFrameCallbackHandle = number;
type VideoWithFrameCallback = HTMLVideoElement & {
  requestVideoFrameCallback?: (callback: (now: DOMHighResTimeStamp, metadata: { presentedFrames?: number; width?: number; height?: number; rtpTimestamp?: number }) => void) => VideoFrameCallbackHandle;
  cancelVideoFrameCallback?: (handle: VideoFrameCallbackHandle) => void;
};
type ReceiverWithJitterBuffer = RTCRtpReceiver & {
  jitterBufferTarget?: number | null;
  playoutDelayHint?: number;
};
type SyncSourceWithCaptureTime = RTCRtpSynchronizationSource & {
  captureTimestamp?: number;
  senderCaptureTimeOffset?: number;
};

const maxIceRestarts = 3;
const iceRestartTimeoutMs = 15_000;
const autoRelayFallbackDelayMs = 5_000;
const relayStatsReportIntervalMs = 3_000;
const maxChannelReconnectAttempts = 1;
const stableConnectionResetMs = 5_000;
const ntpEpochOffsetMs = 2_208_988_800_000;

const overlayZIndex = ref(2050);
let releaseOverlayZIndex: (() => void) | undefined;

const target = remoteDesktopViewerTarget;
const viewerRootRef = ref<HTMLElement | null>(null);
const stageRef = ref<HTMLElement | null>(null);
const videoRef = ref<HTMLVideoElement | null>(null);
const cursorClipRef = ref<HTMLElement | null>(null);
const cursorImageRef = ref<HTMLImageElement | null>(null);

const phase = ref<ViewerPhase>("checking");
const toolbarCollapsed = ref(false);
const statsOpen = ref(false);
const scaleMode = ref<"fit" | "original">("fit");
const isFullscreen = ref(false);
const hasVideoTrack = ref(false);
const frameVisible = ref(false);
const hostReady = ref(false);
const videoReady = computed(() => hasVideoTrack.value && frameVisible.value && hostReady.value);
let feedbackEnabled = false;
let pointerSequence = false;
let pointerSeq = 0;
let lastInputSeq = 0;
let frameEpoch = 0;
let requireNewFrame = false;
let expectedVideoSize: { width: number; height: number } | null = null;
let waitingForFrameAt = 0;
let stalledWindows = 0;
let lastRecoveryAt = 0;
let samplingPeer: RTCPeerConnection | null = null;
const inputChannelOpen = ref(false);
const sessionMode = ref<SessionMode>("viewOnly");
const controlAllowed = ref(false);
const hostPausedControl = ref(false);
const virtualCursorRendered = ref(false);
const screenMenuOpen = ref(false);
const selectedScreen = ref<string | null>(null);
const displayChoices = ref<DisplayInfo[]>([]);
const virtualAllowed = ref(false);
const switchingScreen = ref(false);
const portalPending = ref(false);
const streamId = ref(0);
let acknowledgedStream = 0;
let minRtp: number | null = null;
let fallbackRequested = false;
const quickMenuOpen = ref(false);
const textPopoverOpen = ref(false);
const textToInject = ref("");
const pinInput = ref("");
const pinSubmitting = ref(false);
const pinErrorMessage = ref("");
const pinRemainingAttempts = ref<number | null>(null);
const activePinChallenge = ref<{ challenge: string; saltHex: string; iterations: number } | null>(null);

const remoteCursor = createRemoteCursor(
  {
    stage: () => stageRef.value,
    video: () => videoRef.value,
    clip: () => cursorClipRef.value,
    image: () => cursorImageRef.value,
  },
  {
    onRenderStateChange: rendered => {
      virtualCursorRendered.value = rendered;
    },
    getLocalPositionHoldMs: () => {
      const canControl =
        phase.value === "connected" &&
        videoReady.value &&
        inputChannelOpen.value &&
        sessionMode.value === "control" &&
        !hostPausedControl.value &&
        !textPopoverOpen.value &&
        !quickMenuOpen.value && !screenMenuOpen.value;
      if (!canControl) return 0;
      const rtt = stats.rttMs ?? lastPongRttMs ?? 120;
      return Math.min(1600, Math.max(220, Math.round(rtt * 1.6 + 120)));
    },
  },
);

function shouldIgnoreRemoteKeyTarget(targetEl: EventTarget | null): boolean {
  if (!(targetEl instanceof Element)) return false;
  if (targetEl instanceof HTMLElement && targetEl.isContentEditable) return true;
  const tag = targetEl.tagName.toUpperCase();
  if (
    tag === "INPUT" ||
    tag === "TEXTAREA" ||
    tag === "SELECT" ||
    tag === "BUTTON" ||
    tag === "A"
  ) {
    return true;
  }
  return Boolean(
    targetEl.closest(
      ".toolbarDock, .statsDock, .stateBackdrop, [role='menu'], [role='menuitem'], [role='toolbar']",
    ),
  );
}

const remoteInput = createRemoteInput({
  stage: () => stageRef.value,
  video: () => videoRef.value,
  sendInput: msg => sendInputMessage(msg),
  sendPointer: msg => sendPointerMessage(msg),
  onLocalPointerMove: (x, y) => remoteCursor.setLocalPositionNormalized(x, y),
  shouldIgnoreKeyTarget: shouldIgnoreRemoteKeyTarget,
});

const localShortCode = ref("");
const localViewerFingerprint = ref("");
const lockedHostFingerprint = ref("");
const lockedHostKey = ref("");
const mismatchExpectedFp = ref("");
const mismatchReceivedFp = ref("");
const persistenceNote = ref<string | null>(null);
const streamTransientNotice = ref("");
const errorTitle = ref("");
const errorMessage = ref("");

const confirmExpiresAt = ref(0);
const nowMs = ref(Date.now());

const stats = reactive<RemoteDesktopStatsData>({
  mediaPath: null,
  encoder: "",
  codec: "",
  gpuInput: null,
  hardwareEncode: null,
  captureBackend: "",
  width: 0,
  height: 0,
  displayFps: null,
  hostFps: null,
  rttMs: null,
  packetLossPct: null,
  bitrateBps: null,
  policy: null,
  decodeMs: null,
  encodeMs: null,
  relayBytes: null,
  estimatedLatencyMs: null,
  absCaptureTimeSupported: false,
  iceState: "new",
});

// 运行时资源句柄（全部在 teardown 时彻底清理）
let runGeneration = 0;
let activeSessionId: string | null = null;
let peerConnection: RTCPeerConnection | null = null;
let viewerCertificate: RTCCertificate | null = null;
let baseStunServers: RTCIceServer[] = [];
let currentRoutePolicy: RoutePolicy = "auto";
let hostSelfHostedConfigured = false;
let sessionRelaySource: RelaySource | null = null;
let relayAcquiredForSession = false;
let relayAcquireInFlight = false;
let relayUpgradeQueuedAfterAnswer = false;
let relayFallbackArmed = false;
let relayFallbackTimer: ReturnType<typeof setTimeout> | undefined;
let lastReportedRelayBytes = -1;
let lastRelayReportSentAt = 0;
let controlChannel: RTCDataChannel | null = null;
let cursorChannel: RTCDataChannel | null = null;
let inputChannel: RTCDataChannel | null = null;
let pointerChannel: RTCDataChannel | null = null;
let videoReceiver: RTCRtpReceiver | null = null;
let remoteMediaStream: MediaStream | null = null;
let setupAbortController: AbortController | null = null;
let eventsAbortController: AbortController | null = null;
let remoteDescriptionSet = false;
let hasConnectedOnce = false;
let expectedHostPinnedBeforeSession = false;
let wasHostPinnedAtSessionStart = false;
let enteredPendingConfirm = false;
let sawPendingShortCodeConfirm = false;
let pinPendingVerification = false;
let iceRestartCount = 0;
let iceRestartInFlight = false;
let iceRestartTimer: ReturnType<typeof setTimeout> | undefined;
let channelReconnectAttempts = 0;
let lastConnectedAt = 0;
let hostAbsCaptureTime = false;
let viewerSupportsAbsCaptureTime = false;

let pendingLocalCandidates: SessionIceCandidate[] = [];
let pendingRemoteCandidates: RTCIceCandidateInit[] = [];
let candidateFlushTimer: ReturnType<typeof setTimeout> | undefined;
let countdownTimer: ReturnType<typeof setInterval> | undefined;
let statsTimer: ReturnType<typeof setInterval> | undefined;
let pingTimer: ReturnType<typeof setInterval> | undefined;
let viewportResizeTimer: ReturnType<typeof setTimeout> | undefined;
let stageResizeObserver: ResizeObserver | undefined;
let videoFrameCallbackId: number | null = null;

// 统计差值缓存
let previousVideo: VideoCounters | undefined;
let lastPongRttMs: number | null = null;
const frameTimestamps: number[] = [];

const confirmRemainingSeconds = computed(() => {
  if (!confirmExpiresAt.value) return 0;
  return Math.max(0, Math.ceil((confirmExpiresAt.value - nowMs.value) / 1000));
});

const modeDisplayLabel = computed(() => {
  if (hostPausedControl.value) return "宿主机已暂停控制";
  return formatSessionModeLabel(sessionMode.value);
});

const hostPlatform = ref("windows");
const hostShortcuts = computed(() => {
  if (hostPlatform.value === "macos") {
    return [
      { label: "切换应用（⌘ + Tab）", codes: ["MetaLeft", "Tab"] },
      { label: "聚焦搜索（⌘ + 空格）", codes: ["MetaLeft", "Space"] },
      { label: "访达搜索（⌥ + ⌘ + 空格）", codes: ["AltLeft", "MetaLeft", "Space"] },
    ];
  }
  const switchWindow = { label: "切换窗口（Alt + Tab）", codes: ["AltLeft", "Tab"] };
  if (hostPlatform.value === "linux") {
    return [
      { label: "Super 键", codes: ["MetaLeft"] },
      switchWindow,
      { label: "显示桌面（Super + D）", codes: ["MetaLeft", "KeyD"] },
    ];
  }
  return [
    { label: "开始菜单（Win）", codes: ["MetaLeft"] },
    switchWindow,
    { label: "任务管理器（Ctrl + Shift + Esc）", codes: ["ControlLeft", "ShiftLeft", "Escape"] },
    { label: "显示桌面（Win + D）", codes: ["MetaLeft", "KeyD"] },
  ];
});

const modeSwitchHint = computed(() => {
  if (phase.value !== "connected") return "连接就绪后可切换控制模式";
  if (hostPausedControl.value) return "宿主机本机已暂停控制，需在宿主机恢复";
  if (!controlAllowed.value) return "本次会话仅授予查看权限";
  return sessionMode.value === "control" ? "切换为仅查看（释放全部按下键）" : "切换为键鼠控制模式";
});

const hideNativeCursor = computed(
  () =>
    phase.value === "connected" &&
    videoReady.value &&
    inputChannelOpen.value &&
    sessionMode.value === "control" &&
    !hostPausedControl.value &&
    !textPopoverOpen.value &&
    !quickMenuOpen.value &&
    !screenMenuOpen.value &&
    virtualCursorRendered.value,
);

const statusTone = computed(() => {
  if (phase.value === "connected") return "connected";
  if (phase.value === "error" || phase.value === "fingerprintMismatch") return "danger";
  if (phase.value === "disabled" || phase.value === "unsupported" || phase.value === "reconnecting") return "warning";
  return "pending";
});

const statusText = computed(() => {
  if (phase.value === "connected") {
    if (!videoReady.value) return "正在等待可显示的画面…";
    const pathText = stats.mediaPath ? ` · ${formatMediaPathLabel(stats.mediaPath)}` : "";
    return `已连接${pathText}`;
  }
  if (phase.value === "reconnecting") return "正在恢复连接…";
  if (phase.value === "awaitingConfirm") return "等待宿主机确认";
  if (phase.value === "awaitingPin") return "等待输入无人值守密码";
  if (phase.value === "connecting") return "正在建立媒体连接…";
  if (phase.value === "preparing") return "正在初始化证书…";
  if (phase.value === "checking") return "正在检查宿主机状态…";
  if (phase.value === "disabled") return "宿主机未开启";
  if (phase.value === "unsupported") return "宿主机不支持";
  if (phase.value === "fingerprintMismatch") return "身份校验失败";
  return "已断开";
});

const pendingHeadline = computed(() => {
  if (phase.value === "connected" && portalPending.value) return "等待宿主机选择共享屏幕";
  if (switchingScreen.value) return "正在切换显示器";
  if (phase.value === "connected") return "正在等待桌面画面";
  if (phase.value === "checking") return "正在检查宿主机状态";
  if (phase.value === "preparing") return "正在准备安全连接";
  if (phase.value === "reconnecting") return "网络波动，正在恢复画面";
  return "正在建立 WebRTC 视频通道";
});

const pendingSubtext = computed(() => {
  if (phase.value === "connected" && portalPending.value) return "请在 Linux 宿主机的系统弹窗中选择屏幕，并确认本次共享权限。";
  if (phase.value === "connected") return "收到并显示宿主机画面后才可操作键盘和鼠标。";
  if (phase.value === "reconnecting") return "正在发起 ICE restart 重新协商媒体路径，无需重新确认…";
  if (phase.value === "connecting") return "宿主机已批准连接，正在进行端到端 DTLS 加密握手与直连协商…";
  return "正在读取宿主机能力与持久化查看端证书…";
});

const videoExactStyle = computed<CSSProperties | undefined>(() => {
  if (scaleMode.value !== "original" || stats.width <= 0 || stats.height <= 0) return undefined;
  const dpr = Math.max(1, window.devicePixelRatio || 1);
  return {
    width: `${Math.round(stats.width / dpr)}px`,
    height: `${Math.round(stats.height / dpr)}px`,
  };
});

function resetStatsState() {
  stats.mediaPath = null;
  stats.encoder = "";
  stats.codec = "";
  stats.gpuInput = null;
  screenMenuOpen.value = false;
  switchingScreen.value = false;
  displayChoices.value = [];
  selectedScreen.value = null;
  virtualAllowed.value = false;
  portalPending.value = false;
  minRtp = null;
  streamId.value = 0;
  acknowledgedStream = 0;
  fallbackRequested = false;
  stats.hardwareEncode = null;
  stats.captureBackend = "";
  stats.width = 0;
  stats.height = 0;
  stats.displayFps = null;
  stats.hostFps = null;
  stats.rttMs = null;
  stats.packetLossPct = null;
  stats.bitrateBps = null;
  stats.decodeMs = null;
  stats.encodeMs = null;
  stats.relayBytes = null;
  stats.estimatedLatencyMs = null;
  stats.absCaptureTimeSupported = false;
  stats.iceState = "new";
  previousVideo = undefined;
  stats.policy = null;
  feedbackEnabled = false;
  pointerSequence = false;
  pointerSeq = 0;
  lastInputSeq = 0;
  requireNewFrame = false;
  waitingForFrameAt = 0;
  stalledWindows = 0;
  lastRecoveryAt = 0;
  lastPongRttMs = null;
  lastReportedRelayBytes = -1;
  lastRelayReportSentAt = 0;
  frameTimestamps.length = 0;
}

function toRtcIceServers(servers: IceServerConfig[] | undefined): RTCIceServer[] {
  return (servers ?? []).map(server => ({
    urls: server.urls,
    ...(server.username ? { username: server.username } : {}),
    ...(server.credential ? { credential: server.credential } : {}),
  }));
}

function getCurrentViewport() {
  const stage = stageRef.value;
  const width = Math.max(320, Math.round(stage?.clientWidth || window.innerWidth || 1280));
  const height = Math.max(240, Math.round(stage?.clientHeight || window.innerHeight || 720));
  const dpr = Math.min(4, Math.max(1, Number((window.devicePixelRatio || 1).toFixed(2))));
  return { width, height, dpr, original: scaleMode.value === "original" };
}

function detectAbsCaptureTimeSupport(): boolean {
  try {
    const caps = RTCRtpReceiver.getCapabilities?.("video");
    if (!caps?.headerExtensions) return false;
    return caps.headerExtensions.some(ext => /abs-capture-time/i.test(ext.uri));
  } catch {
    return false;
  }
}

function sendControlMessage(message: ControlOutgoingMessage): boolean {
  if (!controlChannel || controlChannel.readyState !== "open") return false;
  try {
    controlChannel.send(JSON.stringify(message));
    return true;
  } catch {
    return false;
  }
}

function sendInputMessage(message: InputOutgoingMessage): boolean {
  if (message.type !== "releaseAll" && !videoReady.value) return false;
  if (!inputChannel || inputChannel.readyState !== "open") return false;
  try {
    const fence = message.type === "framePresented" || message.type === "mouseButton" || message.type === "wheel" || message.type === "releaseAll";
    if (pointerSequence && fence) {
      const seq = ++pointerSeq;
      inputChannel.send(JSON.stringify({ ...message, seq }));
      lastInputSeq = seq;
    } else {
      inputChannel.send(JSON.stringify(message));
    }
    return true;
  } catch {
    return false;
  }
}

function sendPointerMessage(message: PointerOutgoingMessage): boolean {
  if (!pointerChannel || pointerChannel.readyState !== "open") return false;
  if (pointerChannel.bufferedAmount > 16_384) return false;
  try {
    pointerChannel.send(JSON.stringify(pointerSequence
      ? { ...message, seq: ++pointerSeq, afterInput: lastInputSeq }
      : message));
    return true;
  } catch {
    return false;
  }
}

function closeEventStream() {
  streamTransientNotice.value = "";
  if (!eventsAbortController) return;
  eventsAbortController.abort();
  eventsAbortController = null;
}

function clearIceRestartTimer() {
  if (iceRestartTimer !== undefined) {
    clearTimeout(iceRestartTimer);
    iceRestartTimer = undefined;
  }
}

function clearRelayFallbackTimer() {
  if (relayFallbackTimer !== undefined) {
    clearTimeout(relayFallbackTimer);
    relayFallbackTimer = undefined;
  }
}

function stopCountdownTimer() {
  if (countdownTimer !== undefined) {
    clearInterval(countdownTimer);
    countdownTimer = undefined;
  }
}

function startCountdownTimer(expiresAt: number) {
  stopCountdownTimer();
  confirmExpiresAt.value = expiresAt;
  nowMs.value = Date.now();
  countdownTimer = setInterval(() => {
    nowMs.value = Date.now();
  }, 500);
}

function stopVideoFrameMetrics() {
  const video = videoRef.value as VideoWithFrameCallback | null;
  if (videoFrameCallbackId !== null && video?.cancelVideoFrameCallback) {
    try {
      video.cancelVideoFrameCallback(videoFrameCallbackId);
    } catch {
      // 忽略清理异常
    }
  }
  videoFrameCallbackId = null;
  frameTimestamps.length = 0;
}

function awaitFreshFrame() {
  frameEpoch++;
  requireNewFrame = true;
  frameVisible.value = false;
  previousVideo = undefined;
  stalledWindows = 0;
  waitingForFrameAt = 0;
  remoteInput.setEnabled(false);
  startVideoFrameMetrics();
}

function matchesHostSize(width: number, height: number) {
  return !expectedVideoSize || (width === expectedVideoSize.width && height === expectedVideoSize.height);
}

function videoResized() {
  remoteCursor.scheduleRender();
  const video = videoRef.value;
  // 视频与控制消息走不同通道。视频先切换时也不能沿用旧的输入坐标。
  if (video && frameVisible.value && !matchesHostSize(video.videoWidth, video.videoHeight)) {
    awaitFreshFrame();
  }
}

function markVideoVisible(fresh = false, width?: number, height?: number) {
  if (switchingScreen.value || (requireNewFrame && !fresh)) return;
  const video = videoRef.value;
  if (video && remoteMediaStream && video.srcObject === remoteMediaStream &&
      video.readyState >= 2 && video.videoWidth > 0 && !video.paused &&
      matchesHostSize(video.videoWidth, video.videoHeight) &&
      matchesHostSize(width ?? video.videoWidth, height ?? video.videoHeight)) {
    requireNewFrame = false;
    frameVisible.value = true;
    if (hostReady.value) waitingForFrameAt = 0;
  }
}

function startVideoFrameMetrics() {
  stopVideoFrameMetrics();
  const video = videoRef.value as VideoWithFrameCallback | null;
  if (!video?.requestVideoFrameCallback) return;
  const epoch = frameEpoch;
  const onFrame = (now: DOMHighResTimeStamp, metadata: { width?: number; height?: number; rtpTimestamp?: number }) => {
    if (epoch !== frameEpoch || videoRef.value !== video || !hasVideoTrack.value) return;
    // 新屏与旧屏可能尺寸相同，比较可回绕的 90 kHz RTP 时间戳。
    if (minRtp === null || metadata.rtpTimestamp === undefined || ((metadata.rtpTimestamp - minRtp) | 0) >= 0) {
      markVideoVisible(true, metadata.width, metadata.height);
      if (frameVisible.value) minRtp = null;
    }
    frameTimestamps.push(now);
    const cutoff = now - 1000;
    while (frameTimestamps.length > 0 && frameTimestamps[0]! < cutoff) {
      frameTimestamps.shift();
    }
    stats.displayFps = frameTimestamps.length;
    if (video.videoWidth > 0 && video.videoHeight > 0) {
      stats.width = video.videoWidth;
      stats.height = video.videoHeight;
    }
    if (videoRef.value === video && hasVideoTrack.value) {
      videoFrameCallbackId = video.requestVideoFrameCallback?.(onFrame) ?? null;
    } else {
      videoFrameCallbackId = null;
    }
  };
  videoFrameCallbackId = video.requestVideoFrameCallback(onFrame);
}

function attachStreamToVideo() {
  const video = videoRef.value;
  if (!video || !remoteMediaStream) return;
  if (video.srcObject !== remoteMediaStream) {
    video.srcObject = remoteMediaStream;
  }
  void video.play().catch(() => {});
  startVideoFrameMetrics();
}

watch(videoRef, () => {
  if (remoteMediaStream) attachStreamToVideo();
});

function acknowledgeFrame() {
  if (switchingScreen.value || !videoReady.value || !inputChannelOpen.value || !streamId.value || acknowledgedStream === streamId.value) return;
  if (sendInputMessage({ type: "framePresented", streamId: streamId.value })) acknowledgedStream = streamId.value;
}

watch([videoReady, streamId, inputChannelOpen], acknowledgeFrame);
watch([phase, videoReady], ([nextPhase, hasTrack]) => {
  remoteCursor.setActive(nextPhase === "connected" && hasTrack);
});

watch(
  [phase, videoReady, inputChannelOpen, sessionMode, hostPausedControl, textPopoverOpen, quickMenuOpen, screenMenuOpen],
  ([nextPhase, hasTrack, inputOpen, mode, paused, textOpen, quickOpen, screenOpen]) => {
    const controlCapable =
      nextPhase === "connected" && hasTrack && inputOpen && mode === "control" && !paused;
    const activeControl = controlCapable && !textOpen && !quickOpen && !screenOpen;
    remoteInput.setEnabled(activeControl);
    if (!controlCapable) {
      quickMenuOpen.value = false;
      textPopoverOpen.value = false;
    }
    if (!activeControl) {
      remoteCursor.clearLocalPositionHold();
    }
  },
);

watch(
  scaleMode,
  () => {
    sendControlMessage({ type: "viewport", ...getCurrentViewport() });
    remoteCursor.scheduleRender();
  },
  { flush: "post" },
);

function clearCandidateFlushTimer() {
  if (candidateFlushTimer !== undefined) {
    clearTimeout(candidateFlushTimer);
    candidateFlushTimer = undefined;
  }
}

function stopRuntimeTimers() {
  stopCountdownTimer();
  stopVideoFrameMetrics();
  clearIceRestartTimer();
  clearRelayFallbackTimer();
  clearCandidateFlushTimer();
  if (statsTimer !== undefined) {
    clearInterval(statsTimer);
    statsTimer = undefined;
  }
  if (pingTimer !== undefined) {
    clearInterval(pingTimer);
    pingTimer = undefined;
  }
  if (viewportResizeTimer !== undefined) {
    clearTimeout(viewportResizeTimer);
    viewportResizeTimer = undefined;
  }
  stageResizeObserver?.disconnect();
  stageResizeObserver = undefined;
}

function teardownSession(sendRemoteDisconnect: boolean, reason: string) {
  runGeneration += 1;
  frameEpoch++;
  stopRuntimeTimers();

  if (setupAbortController) {
    setupAbortController.abort();
    setupAbortController = null;
  }
  closeEventStream();

  if (sendRemoteDisconnect) {
    sendControlMessage({ type: "disconnect", reason });
  }

  const sessionToDelete = activeSessionId;
  activeSessionId = null;
  if (sendRemoteDisconnect && sessionToDelete) {
    void deleteRemoteDesktopSession(sessionToDelete).catch(() => {});
  }

  if (controlChannel) {
    controlChannel.onopen = null;
    controlChannel.onmessage = null;
    controlChannel.onclose = null;
    controlChannel.onerror = null;
    try {
      controlChannel.close();
    } catch {
      // 忽略关闭异常
    }
    controlChannel = null;
  }

  if (cursorChannel) {
    cursorChannel.onopen = null;
    cursorChannel.onmessage = null;
    cursorChannel.onclose = null;
    cursorChannel.onerror = null;
    try {
      cursorChannel.close();
    } catch {
      // 忽略关闭异常
    }
    cursorChannel = null;
  }
  remoteCursor.reset();

  remoteInput.setEnabled(false);

  if (inputChannel) {
    inputChannel.onopen = null;
    inputChannel.onmessage = null;
    inputChannel.onclose = null;
    inputChannel.onerror = null;
    try {
      inputChannel.close();
    } catch {
      // 忽略关闭异常
    }
    inputChannel = null;
  }

  if (pointerChannel) {
    pointerChannel.onopen = null;
    pointerChannel.onmessage = null;
    pointerChannel.onclose = null;
    pointerChannel.onerror = null;
    try {
      pointerChannel.close();
    } catch {
      // 忽略关闭异常
    }
    pointerChannel = null;
  }

  if (peerConnection) {
    peerConnection.ontrack = null;
    peerConnection.onicecandidate = null;
    peerConnection.oniceconnectionstatechange = null;
    peerConnection.onconnectionstatechange = null;
    try {
      peerConnection.close();
    } catch {
      // 忽略关闭异常
    }
    peerConnection = null;
  }

  videoReceiver = null;
  remoteMediaStream = null;
  viewerCertificate = null;
  baseStunServers = [];
  currentRoutePolicy = "auto";
  hostSelfHostedConfigured = false;
  sessionRelaySource = null;
  relayAcquiredForSession = false;
  relayAcquireInFlight = false;
  relayUpgradeQueuedAfterAnswer = false;
  relayFallbackArmed = false;
  hasVideoTrack.value = false;
  frameVisible.value = false;
  hostReady.value = false;
  expectedVideoSize = null;
  inputChannelOpen.value = false;
  remoteDescriptionSet = false;
  hasConnectedOnce = false;
  expectedHostPinnedBeforeSession = false;
  wasHostPinnedAtSessionStart = false;
  enteredPendingConfirm = false;
  sawPendingShortCodeConfirm = false;
  pinPendingVerification = false;
  sessionMode.value = "viewOnly";
  controlAllowed.value = false;
  hostPausedControl.value = false;
  virtualCursorRendered.value = false;
  quickMenuOpen.value = false;
  textPopoverOpen.value = false;
  textToInject.value = "";
  pinInput.value = "";
  pinSubmitting.value = false;
  pinErrorMessage.value = "";
  pinRemainingAttempts.value = null;
  activePinChallenge.value = null;
  lastConnectedAt = 0;
  iceRestartInFlight = false;
  iceRestartCount = 0;
  pendingLocalCandidates = [];
  pendingRemoteCandidates = [];

  if (videoRef.value) {
    videoRef.value.srcObject = null;
  }
}

function failWithNetworkGuidance(title: string) {
  const message = hostSelfHostedConfigured
    ? "当前网络无法直连且未能经自建服务器连通，请检查宿主机自建服务器连通性测试与安全组端口（UDP/TCP 3478、UDP 49160–49200）。"
    : "当前网络无法直连，请在宿主机「设置 → 设备互联 → 远程控制 → 自建服务器」配置自建 TURN 服务器后再试。";
  failSession(title, message, true);
}

async function triggerRelayFallbackUpgrade(generation: number, fromFailure = false) {
  if (
    generation !== runGeneration ||
    !peerConnection ||
    !activeSessionId ||
    hasConnectedOnce ||
    relayAcquiredForSession ||
    relayAcquireInFlight ||
    currentRoutePolicy === "directOnly"
  ) {
    if (fromFailure && generation === runGeneration && !hasConnectedOnce && !relayAcquireInFlight) {
      failWithNetworkGuidance("当前网络无法直连");
    }
    return;
  }

  relayAcquireInFlight = true;
  clearRelayFallbackTimer();
  const sessionId = activeSessionId;
  const pc = peerConnection;

  try {
    const relay = await acquireRemoteDesktopSessionRelay(sessionId, setupAbortController?.signal);
    if (generation !== runGeneration || peerConnection !== pc || activeSessionId !== sessionId || hasConnectedOnce) {
      return;
    }
    relayAcquiredForSession = true;
    sessionRelaySource = relay.relaySource;
    const turnServers = toRtcIceServers(relay.iceServers);
    const mergedServers =
      currentRoutePolicy === "relayOnly" ? turnServers : [...baseStunServers, ...turnServers];

    if (typeof pc.setConfiguration === "function") {
      pc.setConfiguration({
        ...(viewerCertificate ? { certificates: [viewerCertificate] } : {}),
        iceServers: mergedServers,
        iceTransportPolicy: currentRoutePolicy === "relayOnly" ? "relay" : "all",
      });
    }

    if (pc.signalingState === "stable" && remoteDescriptionSet) {
      await performIceRestart(generation);
    } else {
      relayUpgradeQueuedAfterAnswer = true;
    }
  } catch (cause) {
    if (generation !== runGeneration) return;
    const errCode = cause instanceof RemoteDesktopApiError ? cause.errorCode : undefined;
    if (errCode === "RELAY_NOT_CONFIGURED" || errCode === "RELAY_DISABLED") {
      if (
        fromFailure ||
        currentRoutePolicy === "relayOnly" ||
        pc.iceConnectionState === "failed" ||
        pc.connectionState === "failed"
      ) {
        failWithNetworkGuidance("当前网络无法直连");
      }
      return;
    }
    if (
      fromFailure ||
      currentRoutePolicy === "relayOnly" ||
      pc.iceConnectionState === "failed" ||
      pc.connectionState === "failed"
    ) {
      failSession("获取中转凭据失败", getApiErrorMessage(cause, "无法向宿主机申请中转凭据，请重试"), true);
    }
  } finally {
    if (generation === runGeneration) {
      relayAcquireInFlight = false;
    }
  }
}

function armPostConfirmRelayPolicy(generation: number) {
  if (generation !== runGeneration || relayFallbackArmed || hasConnectedOnce) return;
  relayFallbackArmed = true;
  if (currentRoutePolicy === "relayOnly") {
    void triggerRelayFallbackUpgrade(generation, false);
    return;
  }
  if (currentRoutePolicy === "auto") {
    clearRelayFallbackTimer();
    relayFallbackTimer = setTimeout(() => {
      relayFallbackTimer = undefined;
      void triggerRelayFallbackUpgrade(generation, false);
    }, autoRelayFallbackDelayMs);
  }
}

function failSession(title: string, message: string, sendRemoteDelete = true) {
  teardownSession(sendRemoteDelete, "viewerError");
  errorTitle.value = title;
  errorMessage.value = message;
  phase.value = "error";
}

function triggerFingerprintMismatch(expectedFp: string, receivedFp: string, sessionIdToDelete?: string | null) {
  if (sessionIdToDelete) {
    void deleteRemoteDesktopSession(sessionIdToDelete).catch(() => {});
  }
  teardownSession(false, "fingerprintMismatch");
  mismatchExpectedFp.value = expectedFp;
  mismatchReceivedFp.value = receivedFp;
  phase.value = "fingerprintMismatch";
}

function flushLocalCandidates() {
  if (!activeSessionId || !remoteDescriptionSet || !pendingLocalCandidates.length) return;
  const sessionId = activeSessionId;
  const batch = pendingLocalCandidates.splice(0, pendingLocalCandidates.length);
  void postSessionCandidates(sessionId, batch).catch(() => {
    // 单批候选上报失败不阻断已连通的候选对
  });
}

function scheduleCandidateFlush() {
  if (!activeSessionId || !remoteDescriptionSet || candidateFlushTimer !== undefined) return;
  candidateFlushTimer = setTimeout(() => {
    candidateFlushTimer = undefined;
    flushLocalCandidates();
  }, 50);
}

async function applyPendingRemoteCandidates(pc: RTCPeerConnection) {
  if (!pendingRemoteCandidates.length) return;
  const queue = pendingRemoteCandidates.splice(0, pendingRemoteCandidates.length);
  for (const item of queue) {
    try {
      await pc.addIceCandidate(item);
    } catch {
      // 忽略无效或过期候选
    }
  }
}

function startViewportObservation() {
  stageResizeObserver?.disconnect();
  const stage = stageRef.value;
  if (!stage || typeof ResizeObserver === "undefined") return;
  stageResizeObserver = new ResizeObserver(() => {
    remoteCursor.scheduleRender();
    if (viewportResizeTimer !== undefined) clearTimeout(viewportResizeTimer);
    viewportResizeTimer = setTimeout(() => {
      viewportResizeTimer = undefined;
      sendControlMessage({ type: "viewport", ...getCurrentViewport() });
    }, 250);
  });
  stageResizeObserver.observe(stage);
}

async function sampleWebRtcStats(generation: number) {
  const pc = peerConnection;
  if (generation !== runGeneration || !pc || samplingPeer === pc) return;
  samplingPeer = pc;
  const epoch = frameEpoch;
  try {
    const report = await pc.getStats();
    if (generation !== runGeneration || pc !== peerConnection || epoch !== frameEpoch) return;
    if (videoFrameCallbackId !== null) {
      const cutoff = performance.now() - 1000;
      while (frameTimestamps.length && frameTimestamps[0]! < cutoff) frameTimestamps.shift();
      stats.displayFps = frameTimestamps.length;
    }
    const videos: VideoCounters[] = [];

    let selectedPairId = "";
    let selectedPair: Record<string, unknown> | null = null;
    const localCandidates = new Map<string, Record<string, unknown>>();
    const remoteCandidates = new Map<string, Record<string, unknown>>();

    report.forEach(entry => {
      const rec = entry as unknown as Record<string, unknown>;
      if (rec.type === "transport" && typeof rec.selectedCandidatePairId === "string") {
        selectedPairId = rec.selectedCandidatePairId;
      } else if (rec.type === "local-candidate" && typeof rec.id === "string") {
        localCandidates.set(rec.id, rec);
      } else if (rec.type === "remote-candidate" && typeof rec.id === "string") {
        remoteCandidates.set(rec.id, rec);
      } else if (rec.type === "inbound-rtp" && (rec.kind ?? rec.mediaType) === "video") {
        const codec = typeof rec.codecId === "string" ? report.get(rec.codecId) : null;
        if (!codec?.mimeType || /^video\/(?:h264|h265|hevc|av1)$/i.test(codec.mimeType)) videos.push(entry as VideoCounters);
      }
    });

    // 切换 SSRC 时上一条流可能仍留在报告里。优先选取最近收到包的主视频流。
    const current = videos.sort((a, b) => (b.lastPacketReceivedTimestamp ?? b.timestamp) -
      (a.lastPacketReceivedTimestamp ?? a.timestamp))[0];
    const windowStats = current ? videoWindow(current, previousVideo) : undefined;
    previousVideo = current;
    stats.bitrateBps = windowStats?.bitrateBps ?? null;
    stats.packetLossPct = windowStats?.lossPct ?? null;
    stats.decodeMs = windowStats?.decodeMs ?? null;
    if (current?.frameWidth && current.frameHeight) {
      stats.width = current.frameWidth;
      stats.height = current.frameHeight;
    }
    let rttMs: number | undefined;

    report.forEach(entry => {
      const rec = entry as unknown as Record<string, unknown>;
      if (rec.type !== "candidate-pair") return;
      if (selectedPairId && rec.id === selectedPairId) {
        selectedPair = rec;
      } else if (!selectedPair && rec.state === "succeeded" && (rec.nominated || rec.selected)) {
        selectedPair = rec;
      }
    });

    if (selectedPair) {
      const pair = selectedPair as Record<string, unknown>;
      if (typeof pair.currentRoundTripTime === "number" && Number.isFinite(pair.currentRoundTripTime)) {
        rttMs = pair.currentRoundTripTime * 1000;
        stats.rttMs = rttMs;
      } else if (lastPongRttMs !== null) {
        stats.rttMs = lastPongRttMs;
      }
      const localCand = typeof pair.localCandidateId === "string" ? localCandidates.get(pair.localCandidateId) : undefined;
      const remoteCand = typeof pair.remoteCandidateId === "string" ? remoteCandidates.get(pair.remoteCandidateId) : undefined;
      const localType = String(localCand?.candidateType ?? "");
      const remoteType = String(remoteCand?.candidateType ?? "");
      const isRelayedPair = localType === "relay" || remoteType === "relay";

      if (!stats.mediaPath) {
        if (isRelayedPair) {
          stats.mediaPath = sessionRelaySource === "official" ? "officialRelay" : "selfHostedRelay";
        } else if (localType === "host" && remoteType === "host") {
          stats.mediaPath = "lan";
        } else if (localType || remoteType) {
          stats.mediaPath = "direct";
        }
      }

      if (isRelayedPair) {
        const sent = typeof pair.bytesSent === "number" && Number.isFinite(pair.bytesSent) ? pair.bytesSent : 0;
        const received =
          typeof pair.bytesReceived === "number" && Number.isFinite(pair.bytesReceived) ? pair.bytesReceived : 0;
        const totalRelayBytes = Math.max(0, Math.round(sent + received));
        stats.relayBytes = totalRelayBytes;
        const now = Date.now();
        if (totalRelayBytes > lastReportedRelayBytes && now - lastRelayReportSentAt >= relayStatsReportIntervalMs) {
          if (sendControlMessage({ type: "clientStats", relayBytes: totalRelayBytes })) {
            lastReportedRelayBytes = totalRelayBytes;
            lastRelayReportSentAt = now;
          }
        }
      }
    } else if (lastPongRttMs !== null) {
      stats.rttMs = lastPongRttMs;
    }

    if (!document.hidden && phase.value === "connected" && hostReady.value) {
      if (feedbackEnabled && windowStats?.feedback && controlChannel && controlChannel.bufferedAmount < 8192) {
        const video = windowStats.feedback;
        if (rttMs !== undefined && rttMs >= 0 && rttMs < 10_000) video.rttMs = Math.round(rttMs);
        sendControlMessage({ type: "clientStats", video });
      }
      stalledWindows = windowStats?.stalled ? stalledWindows + 1 : 0;
      if (stalledWindows >= 2 && frameVisible.value) {
        awaitFreshFrame();
      } else if (videoFrameCallbackId === null && windowStats?.decoded) {
        // 没有 requestVideoFrameCallback 的查看端用新解码帧计数恢复。
        markVideoVisible(true, current?.frameWidth, current?.frameHeight);
      }
    } else {
      stalledWindows = 0;
    }

    // 若浏览器与宿主机均支持 abs-capture-time，计算端到端参考估算
    let estimated: number | null = null;
    if (hostAbsCaptureTime && videoReceiver && typeof videoReceiver.getSynchronizationSources === "function") {
      const sources = videoReceiver.getSynchronizationSources() as SyncSourceWithCaptureTime[];
      const src = sources[0];
      if (src && typeof src.captureTimestamp === "number" && typeof src.timestamp === "number") {
        let captureMs = src.captureTimestamp;
        if (captureMs > ntpEpochOffsetMs) captureMs -= ntpEpochOffsetMs;
        if (typeof src.senderCaptureTimeOffset === "number" && Number.isFinite(src.senderCaptureTimeOffset)) {
          captureMs += src.senderCaptureTimeOffset;
        }
        const diff = src.timestamp - captureMs;
        if (Number.isFinite(diff) && diff >= 0 && diff < 5000) {
          estimated = diff;
        }
      }
    }
    stats.estimatedLatencyMs = estimated;
  } catch {
    // 忽略单次采样失败
  } finally {
    if (samplingPeer === pc) samplingPeer = null;
  }
}

function startStatsAndPingLoops(generation: number) {
  if (statsTimer !== undefined) clearInterval(statsTimer);
  if (pingTimer !== undefined) clearInterval(pingTimer);
  statsTimer = setInterval(() => {
    if (generation !== runGeneration) return;
    if (phase.value === "connected" && !videoReady.value && !document.hidden) {
      const now = performance.now();
      if (!waitingForFrameAt) waitingForFrameAt = now;
      if (!fallbackRequested && stats.codec && stats.codec !== "H.264" && now - waitingForFrameAt >= 5000) useH264();
      if (now - waitingForFrameAt >= (portalPending.value ? 110_000 : 15_000)) {
        failSession("未能显示远程画面", "请检查宿主机屏幕采集权限、查看端 H.264 解码支持与网络连接。", true);
        return;
      }
      if (!portalPending.value && now - waitingForFrameAt >= 1500 && (!lastRecoveryAt || now - lastRecoveryAt >= 5000)) {
        if (sendControlMessage({ type: "requestKeyframe" })) lastRecoveryAt = now;
      }
    } else {
      waitingForFrameAt = 0;
    }
    acknowledgeFrame();
    void sampleWebRtcStats(generation);
  }, 1000);
  pingTimer = setInterval(() => {
    sendControlMessage({ type: "ping", ts: Date.now() });
  }, 5000);
}

function handleControlMessage(raw: string, generation: number) {
  if (generation !== runGeneration) return;
  let message: ControlIncomingMessage;
  try {
    message = JSON.parse(raw) as ControlIncomingMessage;
  } catch {
    return;
  }

  if (message.type === "pinChallenge") {
    const pinKey = lockedHostKey.value || target.value.hostKey;
    const currentPinned = getPinnedHostFingerprint(pinKey);
    if (!wasHostPinnedAtSessionStart || !currentPinned || !lockedHostFingerprint.value) {
      failSession(
        "首次连接需宿主机本机确认",
        "本地尚未固定该宿主机的证书指纹，安全策略禁止在未固定证书的宿主机上输入无人值守密码。请在宿主机本机重新核对 6 位短码。",
        true,
      );
      return;
    }
    if (currentPinned.hostFingerprint !== lockedHostFingerprint.value) {
      triggerFingerprintMismatch(currentPinned.hostFingerprint, lockedHostFingerprint.value, activeSessionId);
      return;
    }
    activePinChallenge.value = {
      challenge: message.challenge,
      saltHex: message.saltHex,
      iterations: message.iterations,
    };
    pinPendingVerification = true;
    pinInput.value = "";
    pinErrorMessage.value = "";
    pinRemainingAttempts.value = null;
    pinSubmitting.value = false;
    phase.value = "awaitingPin";
    return;
  }

  if (message.type === "pinResult") {
    pinSubmitting.value = false;
    if (message.ok) {
      pinPendingVerification = false;
      activePinChallenge.value = null;
      pinInput.value = "";
      pinErrorMessage.value = "";
      pinRemainingAttempts.value = null;
      sessionMode.value = message.mode;
      controlAllowed.value = Boolean(message.controlAllowed);
      hasConnectedOnce = true;
      phase.value = "connecting";
    } else if (message.nextChallenge && activePinChallenge.value) {
      activePinChallenge.value = {
        ...activePinChallenge.value,
        challenge: message.nextChallenge,
      };
      pinInput.value = "";
      pinErrorMessage.value = message.message || "无人值守密码不正确，请重试";
      pinRemainingAttempts.value =
        typeof message.remainingAttempts === "number" ? message.remainingAttempts : null;
      phase.value = "awaitingPin";
    } else {
      pinPendingVerification = false;
      activePinChallenge.value = null;
      pinInput.value = "";
      failSession(
        "无人值守密码验证失败",
        message.message || "无人值守密码验证未通过，连接已结束。",
        false,
      );
    }
    return;
  }

  if (message.type === "ready") {
    const readyHostFp = normalizeFingerprint(message.hostFingerprint);
    if (!readyHostFp || readyHostFp !== lockedHostFingerprint.value) {
      triggerFingerprintMismatch(lockedHostFingerprint.value, readyHostFp || message.hostFingerprint, activeSessionId);
      return;
    }
    pinPendingVerification = false;
    activePinChallenge.value = null;
    sessionMode.value = message.mode;
    controlAllowed.value = message.controlAllowed ?? message.mode === "control";
    hostPausedControl.value = Boolean(message.hostPausedControl);
    stats.mediaPath = message.mediaPath;
    expectedVideoSize = { width: message.width, height: message.height };
    const video = videoRef.value;
    if (video && frameVisible.value && !matchesHostSize(video.videoWidth, video.videoHeight)) awaitFreshFrame();
    hostReady.value = true;
    feedbackEnabled = message.feedbackVersion === 1;
    pointerSequence = message.pointerSequence === true;
    portalPending.value = false;
    waitingForFrameAt = 0;
    acknowledgedStream = 0;
    if (message.video) applyStreamInfo(message.video);
    stats.encoder = message.encoder;
    stats.hardwareEncode = message.hardwareEncode;
    stats.captureBackend = message.captureBackend;
    hostAbsCaptureTime = Boolean(message.absCaptureTime);
    stats.absCaptureTimeSupported = hostAbsCaptureTime && viewerSupportsAbsCaptureTime;
    if (message.width > 0) stats.width = message.width;
    if (message.height > 0) stats.height = message.height;
    phase.value = "connected";
    hasConnectedOnce = true;
    return;
  }

  if (message.type === "displays") {
    displayChoices.value = message.displays;
    return;
  }
  if (message.type === "displayRejected") {
    // 切换期间宿主会丢弃在途 ACK。拒绝后保留原流，但要重新看到它的画面再确认。
    acknowledgedStream = 0;
    switchingScreen.value = false;
    awaitFreshFrame();
    toast.warning(message.message);
    sendControlMessage({ type: "requestKeyframe" });
    return;
  }
  if (message.type === "displayChanged") {
    switchingScreen.value = false;
    if (message.video) applyStreamInfo(message.video);
    expectedVideoSize = { width: message.width, height: message.height };
    awaitFreshFrame();
    if (message.width > 0) stats.width = message.width;
    if (message.height > 0) stats.height = message.height;
    remoteCursor.scheduleRender();
    return;
  }

  if (message.type === "mediaPathChanged") {
    stats.mediaPath = message.mediaPath;
    return;
  }

  if (message.type === "iceServersRefresh") {
    const pc = peerConnection;
    if (pc && typeof pc.setConfiguration === "function") {
      const refreshed = toRtcIceServers(message.iceServers);
      const mergedServers =
        currentRoutePolicy === "relayOnly" ? refreshed : [...baseStunServers, ...refreshed];
      try {
        pc.setConfiguration({
          ...(viewerCertificate ? { certificates: [viewerCertificate] } : {}),
          iceServers: mergedServers,
          iceTransportPolicy: currentRoutePolicy === "relayOnly" ? "relay" : "all",
        });
      } catch {
        // 忽略不支持即时更新配置的浏览器实现
      }
      if (
        !iceRestartInFlight &&
        remoteDescriptionSet &&
        pc.signalingState === "stable" &&
        (stats.mediaPath === "selfHostedRelay" ||
          stats.mediaPath === "officialRelay" ||
          currentRoutePolicy === "relayOnly")
      ) {
        void performIceRestart(generation, { proactiveRefresh: true });
      }
    }
    return;
  }

  if (message.type === "modeChanged") {
    const prevPaused = hostPausedControl.value;
    const prevMode = sessionMode.value;
    sessionMode.value = message.mode;
    if (typeof message.hostPausedControl === "boolean") {
      hostPausedControl.value = message.hostPausedControl;
    }
    if (message.mode !== "control" || hostPausedControl.value) {
      remoteInput.sendReleaseAll();
    }
    if (message.byHost) {
      if (hostPausedControl.value && !prevPaused) {
        toast.info("宿主机已暂停远程控制，当前切换为仅查看");
      } else if (!hostPausedControl.value && prevPaused && message.mode === "control") {
        toast.info("宿主机已恢复远程控制");
      } else if (message.mode !== prevMode) {
        toast.info(`宿主机已将模式切换为「${formatSessionModeLabel(message.mode)}」`);
      }
    }
    return;
  }

  if (message.type === "stats") {
    if (message.policy && Number.isFinite(message.policy.targetBps) && Number.isFinite(message.policy.fpsLimit)) {
      stats.policy = message.policy;
      if (typeof message.policy.gpuInput === "boolean") stats.gpuInput = message.policy.gpuInput;
    }
    if (Number.isFinite(message.fps)) stats.hostFps = message.fps;
    if (Number.isFinite(message.encodeMs)) stats.encodeMs = message.encodeMs;
    if (stats.bitrateBps === null && Number.isFinite(message.bitrateBps)) {
      stats.bitrateBps = message.bitrateBps;
    }
    return;
  }

  if (message.type === "pong") {
    const rtt = Date.now() - message.ts;
    if (Number.isFinite(rtt) && rtt >= 0 && rtt < 60_000) {
      lastPongRttMs = rtt;
    }
    return;
  }

  if (message.type === "error") {
    failSession("宿主机返回错误", message.message || `错误码：${message.code}`, true);
    return;
  }

  if (message.type === "disconnect") {
    const reasonText = message.reason === "pin_auth_timeout"
      ? "无人值守密码验证超时，宿主机已断开连接。"
      : message.reason === "pin_locked"
        ? "无人值守密码输错次数过多，已暂时锁定连接。"
        : message.reason === "pin_rejected"
          ? "无人值守密码验证未通过，宿主机已断开连接。"
          : message.reason
            ? `宿主机已断开连接（${message.reason}）`
            : "宿主机已断开连接";
    teardownSession(false, "hostDisconnected");
    errorTitle.value = "会话已结束";
    errorMessage.value = reasonText;
    phase.value = "error";
  }
}

function openSessionEventStream(sessionId: string, generation: number) {
  closeEventStream();
  const controller = new AbortController();
  eventsAbortController = controller;

  void subscribeSessionEvents(
    sessionId,
    {
      onConnected: () => {
        if (generation !== runGeneration || controller.signal.aborted) return;
        streamTransientNotice.value = "";
      },
      onEvent: event => {
        if (generation !== runGeneration || controller.signal.aborted) return;
        streamTransientNotice.value = "";
        void handleStreamEvent(event, sessionId, generation);
      },
      onTransientError: (_error, attempt) => {
        if (generation !== runGeneration || controller.signal.aborted) return;
        streamTransientNotice.value =
          attempt > 1
            ? `事件流短暂波动，正在自动重连（第 ${attempt} 次）…`
            : "事件流短暂波动，正在自动重连…";
      },
      onStreamError: error => {
        if (generation !== runGeneration || controller.signal.aborted) return;
        streamTransientNotice.value = "";
        const msg = getApiErrorMessage(error, "会话事件流中断");
        if (phase.value !== "connected") {
          failSession("信令连接中断", msg, false);
        }
      },
    },
    controller.signal,
  );
}

async function handleStreamEvent(event: SessionStreamEvent, sessionId: string, generation: number) {
  if (generation !== runGeneration || activeSessionId !== sessionId) return;

  if (event.type === "heartbeat") return;

  if (event.type === "state") {
    if (event.state === "pending" && phase.value !== "connected") {
      enteredPendingConfirm = true;
      phase.value = "awaitingConfirm";
    } else if ((event.state === "approved" || event.state === "connecting") && phase.value === "awaitingConfirm") {
      stopCountdownTimer();
      if (enteredPendingConfirm) {
        sawPendingShortCodeConfirm = true;
      }
      phase.value = "connecting";
      armPostConfirmRelayPolicy(generation);
    } else if (event.state === "closed") {
      teardownSession(false, "hostClosed");
      errorTitle.value = "会话已结束";
      errorMessage.value = "宿主机已关闭当前远程查看会话。";
      phase.value = "error";
    }
    return;
  }

  if (event.type === "confirmed") {
    stopCountdownTimer();
    if (enteredPendingConfirm || phase.value === "awaitingConfirm") {
      sawPendingShortCodeConfirm = true;
    }
    if (event.mode) {
      sessionMode.value = event.mode;
      controlAllowed.value = event.mode === "control";
    }
    if (phase.value !== "connected" && phase.value !== "awaitingPin") {
      phase.value = "connecting";
    }
    armPostConfirmRelayPolicy(generation);
    return;
  }

  if (event.type === "rejected") {
    teardownSession(false, "rejected");
    errorTitle.value = "宿主机已拒绝连接";
    errorMessage.value = event.reason || "宿主机未允许本次远程查看请求。";
    phase.value = "error";
    return;
  }

  if (event.type === "answer") {
    const pc = peerConnection;
    if (!pc || pc.signalingState !== "have-local-offer") return;
    const sdpFp = extractSdpFingerprint(event.sdp);
    const eventHostFp = normalizeFingerprint(event.hostFingerprint);
    const pinKey = lockedHostKey.value || target.value.hostKey;
    const pinned = getPinnedHostFingerprint(pinKey);

    if (
      !sdpFp ||
      !eventHostFp ||
      !lockedHostFingerprint.value ||
      sdpFp !== lockedHostFingerprint.value ||
      eventHostFp !== lockedHostFingerprint.value ||
      (pinned && pinned.hostFingerprint !== sdpFp)
    ) {
      triggerFingerprintMismatch(
        pinned?.hostFingerprint || lockedHostFingerprint.value,
        sdpFp || eventHostFp || event.hostFingerprint || "",
        sessionId,
      );
      return;
    }

    try {
      await pc.setRemoteDescription({ type: "answer", sdp: event.sdp });
      if (generation !== runGeneration) return;
      remoteDescriptionSet = true;
      await applyPendingRemoteCandidates(pc);
      flushLocalCandidates();
      armPostConfirmRelayPolicy(generation);
      if (relayUpgradeQueuedAfterAnswer && generation === runGeneration) {
        relayUpgradeQueuedAfterAnswer = false;
        void performIceRestart(generation);
      }
    } catch (cause) {
      if (generation !== runGeneration) return;
      failSession("应用应答失败", getApiErrorMessage(cause, "无法完成 WebRTC 应答协商"), true);
    }
    return;
  }

  if (event.type === "candidate") {
    const pc = peerConnection;
    if (!pc || !event.candidate) return;
    const candidateInit: RTCIceCandidateInit = {
      candidate: event.candidate,
      sdpMid: event.sdpMid ?? undefined,
      sdpMLineIndex: event.sdpMLineIndex ?? undefined,
    };
    if (remoteDescriptionSet) {
      void pc.addIceCandidate(candidateInit).catch(() => {});
    } else {
      pendingRemoteCandidates.push(candidateInit);
    }
    return;
  }

  if (event.type === "error") {
    failSession("远程桌面连接出错", event.message || `错误码：${event.code}`, false);
    return;
  }

  if (event.type === "closed") {
    teardownSession(false, "closed");
    errorTitle.value = "会话已结束";
    errorMessage.value = event.reason || "宿主机已结束当前远程查看会话。";
    phase.value = "error";
  }
}

function handleUnexpectedChannelClosed(generation: number) {
  if (generation !== runGeneration) return;
  // 先关闭事件流并停止重连定时器，确保任何分支绝不残留未关闭的 HTTP 事件流。
  closeEventStream();
  clearIceRestartTimer();

  if (lastConnectedAt > 0 && Date.now() - lastConnectedAt >= stableConnectionResetMs) {
    channelReconnectAttempts = 0;
  }

  if (channelReconnectAttempts < maxChannelReconnectAttempts) {
    channelReconnectAttempts += 1;
    teardownSession(true, "controlChannelClosed");
    toast.info("控制通道已中断，正在自动重新建立连接…");
    void startSession({ preserveReconnectBudget: true });
    return;
  }

  failSession("控制通道已断开", "远程桌面控制通道意外关闭，自动重连未能恢复，请手动重新连接。", true);
}

async function performIceRestart(generation: number, options?: { proactiveRefresh?: boolean }) {
  if (generation !== runGeneration || !peerConnection || !activeSessionId || iceRestartInFlight) return;
  if (hasConnectedOnce && (!controlChannel || controlChannel.readyState !== "open")) {
    handleUnexpectedChannelClosed(generation);
    return;
  }
  if (!hasConnectedOnce && (!controlChannel || controlChannel.readyState === "closing" || controlChannel.readyState === "closed")) {
    failSession("控制通道建立失败", "控制数据通道在建连阶段已关闭，请重新连接。", true);
    return;
  }
  const proactiveRefresh = Boolean(options?.proactiveRefresh);
  if (!proactiveRefresh && iceRestartCount >= maxIceRestarts) {
    closeEventStream();
    failWithNetworkGuidance("当前网络无法直连");
    return;
  }
  iceRestartInFlight = true;
  if (!proactiveRefresh) {
    iceRestartCount += 1;
  }
  if (hasConnectedOnce && !proactiveRefresh) {
    phase.value = "reconnecting";
    awaitFreshFrame();
  }
  clearCandidateFlushTimer();
  pendingLocalCandidates = [];
  pendingRemoteCandidates = [];
  remoteDescriptionSet = false;

  const sessionId = activeSessionId;
  const pc = peerConnection;

  clearIceRestartTimer();
  iceRestartTimer = setTimeout(() => {
    iceRestartTimer = undefined;
    if (generation !== runGeneration || !iceRestartInFlight) return;
    iceRestartInFlight = false;
    closeEventStream();
    if (hasConnectedOnce && (!controlChannel || controlChannel.readyState !== "open")) {
      handleUnexpectedChannelClosed(generation);
      return;
    }
    if (!hasConnectedOnce && (!controlChannel || controlChannel.readyState === "closing" || controlChannel.readyState === "closed")) {
      failSession("控制通道建立失败", "控制数据通道在建连阶段已关闭，请重新连接。", true);
      return;
    }
    if (
      remoteDescriptionSet &&
      (pc.iceConnectionState === "connected" || pc.iceConnectionState === "completed") &&
      controlChannel?.readyState === "open"
    ) {
      iceRestartCount = 0;
      if (pinPendingVerification) {
        phase.value = activePinChallenge.value ? "awaitingPin" : "connecting";
      } else {
        if (phase.value === "reconnecting") awaitFreshFrame();
        phase.value = "connected";
        hasConnectedOnce = true;
        if (!lastConnectedAt) lastConnectedAt = Date.now();
      }
      return;
    }
    if (proactiveRefresh || iceRestartCount < maxIceRestarts) {
      void performIceRestart(generation);
      return;
    }
    failWithNetworkGuidance("当前网络无法直连");
  }, iceRestartTimeoutMs);

  try {
    closeEventStream();
    const offer = await pc.createOffer({ iceRestart: true });
    if (generation !== runGeneration) return;
    if (!offer.sdp) {
      throw new Error("无法生成 ICE restart Offer");
    }
    await pc.setLocalDescription(offer);
    if (generation !== runGeneration) return;
    await postSessionOffer(sessionId, offer.sdp);
    if (generation !== runGeneration) return;
    // 宿主机收到 POST /sessions/{id}/offer 时才清空旧事件缓冲，成功后再重开事件流避免重放旧 Answer。
    openSessionEventStream(sessionId, generation);
  } catch (cause) {
    if (generation !== runGeneration) return;
    clearIceRestartTimer();
    iceRestartInFlight = false;
    closeEventStream();
    failSession("自动重连失败", getApiErrorMessage(cause, "ICE restart 发起失败，请手动重新连接。"), true);
  }
}

async function startSession(options?: { preserveReconnectBudget?: boolean }) {
  if (isLinuxDesktop) return;
  if (!options?.preserveReconnectBudget) {
    channelReconnectAttempts = 0;
  }
  teardownSession(false, "restart");
  resetStatsState();

  const generation = ++runGeneration;
  const setupController = new AbortController();
  setupAbortController = setupController;

  phase.value = "checking";
  errorTitle.value = "";
  errorMessage.value = "";
  localShortCode.value = "";
  localViewerFingerprint.value = "";
  lockedHostFingerprint.value = "";
  lockedHostKey.value = target.value.hostKey;
  mismatchExpectedFp.value = "";
  mismatchReceivedFp.value = "";
  persistenceNote.value = null;
  streamTransientNotice.value = "";

  try {
    // 1. 查询宿主机远控状态与 ICE 配置
    const status = await fetchRemoteDesktopStatus(setupController.signal);
    if (generation !== runGeneration) return;

    if (!status.supported) {
      errorMessage.value = status.platformNote || "宿主机当前平台暂不支持远程桌面。";
      phase.value = "unsupported";
      return;
    }

    if (!status.enabled) {
      phase.value = "disabled";
      return;
    }

    hostPlatform.value = status.capabilities.platform ?? "windows";
    portalPending.value = hostPlatform.value === "linux" && status.capabilities.displays.length === 0;
    const statusHostDeviceId = status.hostDeviceId?.trim() || "";
    if (!statusHostDeviceId) {
      failSession(
        "宿主机设备标识校验失败，已终止会话",
        "状态查询未返回有效的宿主机设备标识，已终止会话。",
        true,
      );
      return;
    }
    const authoritativeHostKey = resolveAuthoritativeHostKey(statusHostDeviceId, target.value.hostKey);
    lockedHostKey.value = authoritativeHostKey;
    updateRemoteDesktopViewerHostKey(authoritativeHostKey);
    const initialPinned = getPinnedHostFingerprint(authoritativeHostKey);

    // 2. 载入持久查看端证书
    phase.value = "preparing";
    const identity = await getOrCreateViewerIdentity();
    if (generation !== runGeneration) return;
    persistenceNote.value = identity.persistenceNote;

    // 3. 创建 RTCPeerConnection（确认前只用 STUN，不携带 TURN 凭据；仅中转模式先发无候选 Offer）
    viewerCertificate = identity.certificate;
    currentRoutePolicy = status.routePolicy;
    hostSelfHostedConfigured = Boolean(status.selfHostedConfigured);
    const iceServers = toRtcIceServers(status.iceServers);
    baseStunServers = iceServers;
    const pc = new RTCPeerConnection({
      certificates: [identity.certificate],
      iceServers: status.routePolicy === "relayOnly" ? [] : iceServers,
      iceTransportPolicy: status.routePolicy === "relayOnly" ? "relay" : "all",
    });
    peerConnection = pc;

    viewerSupportsAbsCaptureTime = detectAbsCaptureTimeSupport();
    pc.addTransceiver("video", { direction: "recvonly" });

    const dc = pc.createDataChannel("control", { ordered: true });
    controlChannel = dc;

    const cursorDc = pc.createDataChannel("cursor", { ordered: true });
    cursorChannel = cursorDc;
    cursorDc.onmessage = event => {
      if (generation === runGeneration && typeof event.data === "string") {
        remoteCursor.handleMessage(event.data);
      }
    };
    cursorDc.onclose = () => {
      if (generation === runGeneration) {
        remoteCursor.setActive(false);
      }
    };

    const inputDc = pc.createDataChannel("input", { ordered: true });
    inputChannel = inputDc;
    inputDc.onopen = () => {
      if (generation === runGeneration) {
        inputChannelOpen.value = true;
      }
    };
    inputDc.onclose = () => {
      if (generation === runGeneration) {
        inputChannelOpen.value = false;
        remoteInput.setEnabled(false);
      }
    };

    const pointerDc = pc.createDataChannel("pointer", { ordered: false, maxRetransmits: 0 });
    pointerChannel = pointerDc;

    pc.ontrack = event => {
      if (generation !== runGeneration) return;
      if (event.track.kind !== "video") return;
      frameVisible.value = false;
      previousVideo = undefined;
      event.track.onended = () => {
        if (generation === runGeneration && videoReceiver === event.receiver && peerConnection === pc) {
          frameVisible.value = false;
          remoteInput.setEnabled(false);
          failSession("宿主机已停止视频传输", "远程视频轨道已结束，请重新连接。", true);
        }
      };
      videoReceiver = event.receiver;
      // Chromium / WebView2 压低播放延迟提示与抖动缓冲至最小
      const receiver = event.receiver as ReceiverWithJitterBuffer;
      if ("playoutDelayHint" in receiver) {
        try {
          receiver.playoutDelayHint = 0;
        } catch {
          // 忽略不支持写入 0 的环境
        }
      }
      if ("jitterBufferTarget" in receiver) {
        try {
          receiver.jitterBufferTarget = 0;
        } catch {
          // 忽略不支持写入 0 的环境
        }
      }
      remoteMediaStream = event.streams[0] ?? new MediaStream([event.track]);
      hasVideoTrack.value = true;
      attachStreamToVideo();
    };

    pc.onicecandidate = event => {
      if (generation !== runGeneration) return;
      if (!event.candidate || !event.candidate.candidate) return;
      pendingLocalCandidates.push({
        candidate: event.candidate.candidate,
        sdpMid: event.candidate.sdpMid,
        sdpMLineIndex: event.candidate.sdpMLineIndex,
      });
      if (remoteDescriptionSet && activeSessionId) {
        scheduleCandidateFlush();
      }
    };

    pc.oniceconnectionstatechange = () => {
      if (generation !== runGeneration || peerConnection !== pc) return;
      stats.iceState = pc.iceConnectionState;
      if (iceRestartInFlight && !remoteDescriptionSet) return;
      if (pc.iceConnectionState === "connected" || pc.iceConnectionState === "completed") {
        if (!remoteDescriptionSet) return;
        clearIceRestartTimer();
        clearRelayFallbackTimer();
        iceRestartInFlight = false;
        iceRestartCount = 0;
        if (controlChannel?.readyState === "open") {
          // ICE restart 完成后再次立即关闭 HTTP 事件流，避免残留长流。
          closeEventStream();
          if (pinPendingVerification) {
            phase.value = activePinChallenge.value ? "awaitingPin" : "connecting";
          } else {
            if (phase.value === "reconnecting") awaitFreshFrame();
            phase.value = "connected";
            hasConnectedOnce = true;
            if (!lastConnectedAt) lastConnectedAt = Date.now();
          }
        } else if (hasConnectedOnce) {
          // 已关闭的 control DataChannel 不会随 ICE 恢复自动重开，立即关闭事件流并转入干净重建或报错结束。
          handleUnexpectedChannelClosed(generation);
        } else if (!controlChannel || controlChannel.readyState === "closing" || controlChannel.readyState === "closed") {
          closeEventStream();
          failSession("控制通道建立失败", "控制数据通道在建连阶段已关闭，请重新连接。", true);
        }
      } else if ((pc.iceConnectionState === "disconnected" || pc.iceConnectionState === "failed") && hasConnectedOnce) {
        if (!controlChannel || controlChannel.readyState !== "open") {
          handleUnexpectedChannelClosed(generation);
        } else {
          void performIceRestart(generation);
        }
      } else if (pc.iceConnectionState === "failed" && !hasConnectedOnce) {
        if (
          (currentRoutePolicy === "auto" || currentRoutePolicy === "relayOnly") &&
          relayFallbackArmed &&
          !relayAcquiredForSession
        ) {
          if (!relayAcquireInFlight) {
            void triggerRelayFallbackUpgrade(generation, true);
          }
        } else {
          failWithNetworkGuidance("当前网络无法直连");
        }
      }
    };

    pc.onconnectionstatechange = () => {
      if (generation !== runGeneration || peerConnection !== pc) return;
      if (
        phase.value === "connecting" &&
        !iceRestartInFlight &&
        !relayAcquireInFlight &&
        (pc.connectionState === "failed" || pc.connectionState === "closed")
      ) {
        if (
          pc.connectionState === "failed" &&
          !hasConnectedOnce &&
          (currentRoutePolicy === "auto" || currentRoutePolicy === "relayOnly") &&
          relayFallbackArmed &&
          !relayAcquiredForSession
        ) {
          void triggerRelayFallbackUpgrade(generation, true);
          return;
        }
        failWithNetworkGuidance("当前网络无法直连");
      }
    };

    dc.onopen = () => {
      if (generation !== runGeneration) return;
      // 关键：control DataChannel 连通后立即关闭 HTTP 事件流，不再占用中继长流。
      closeEventStream();
      clearIceRestartTimer();
      clearRelayFallbackTimer();
      stopCountdownTimer();
      iceRestartInFlight = false;
      iceRestartCount = 0;

      // 首次短码确认通过并成功完成 DTLS 握手后，按权威宿主机键固定指纹。
      const pinKey = lockedHostKey.value || target.value.hostKey;
      if (!expectedHostPinnedBeforeSession && !sawPendingShortCodeConfirm) {
        failSession(
          "首次连接需宿主机本机确认",
          "本次会话未完成首次 6 位短码确认流程，已安全中止连接。",
          true,
        );
        return;
      }
      if (!pinPendingVerification && !expectedHostPinnedBeforeSession && sawPendingShortCodeConfirm && lockedHostFingerprint.value) {
        pinHostFingerprint(pinKey, lockedHostFingerprint.value, target.value.hostName);
        expectedHostPinnedBeforeSession = true;
      }

      hasConnectedOnce = !pinPendingVerification;
      lastConnectedAt = Date.now();
      phase.value = pinPendingVerification
        ? (activePinChallenge.value ? "awaitingPin" : "connecting")
        : "connected";

      sendControlMessage({
        type: "ready",
        viewerVersion: String(import.meta.env.appVersion ?? "0.0.0"),
        supportsAbsCaptureTime: viewerSupportsAbsCaptureTime,
        frameAck: true,
      });
      sendControlMessage({
        type: "viewport",
        ...getCurrentViewport(),
      });
      startViewportObservation();
      startStatsAndPingLoops(generation);
    };

    dc.onmessage = event => {
      if (typeof event.data === "string") {
        handleControlMessage(event.data, generation);
      }
    };

    dc.onclose = () => {
      if (generation !== runGeneration) return;
      if (phase.value === "connected" || phase.value === "reconnecting") {
        handleUnexpectedChannelClosed(generation);
      } else if (phase.value === "awaitingPin") {
        failSession("密码验证已中断", "控制通道在无人值守密码验证完成前已关闭，请重新连接。", false);
      } else if (phase.value === "connecting") {
        failSession("控制通道建立失败", "控制数据通道在建连阶段已关闭，请重新连接。", true);
      }
    };

    // 4. 生成 Offer 并提交会话
    const offer = await pc.createOffer();
    if (generation !== runGeneration || !offer.sdp) return;
    if (!supportsDesktopVideo(offer.sdp)) {
      failSession("当前查看端缺少兼容的 H.264 格式", "请使用支持 WebRTC H.264 Baseline 分片传输的系统浏览器打开接力页面。", false);
      return;
    }
    await pc.setLocalDescription(offer);
    if (generation !== runGeneration) return;

    const viewerFp = extractSdpFingerprint(offer.sdp) || identity.fingerprint;
    if (!viewerFp) {
      failSession("证书指纹缺失", "无法从 WebRTC Offer 提取有效的 SHA-256 证书指纹。", false);
      return;
    }
    localViewerFingerprint.value = viewerFp;

    const viewOnly = status.capabilities.controlSupported === false;
    const requestedMode: SessionMode = viewOnly ? "viewOnly" : (target.value.initialMode ?? "control");
    if (viewOnly && status.platformNote) toast.info(status.platformNote);
    const created = await createRemoteDesktopSession(
      {
        offerSdp: offer.sdp,
        mode: requestedMode,
        viewport: getCurrentViewport(),
        displayId: null,
        videoCodecs: desktopVideoCodecs(offer.sdp, status.capabilities.codecs),
        viewerName: buildDefaultViewerName(),
        requireHostConfirm: !initialPinned,
      },
      setupController.signal,
    );
    if (generation !== runGeneration) {
      void deleteRemoteDesktopSession(created.sessionId).catch(() => {});
      return;
    }

    activeSessionId = created.sessionId;
    sessionMode.value = created.mode;
    controlAllowed.value = created.mode === "control";
    pinPendingVerification = Boolean(created.pinRequired);
    const createdHostDeviceId = created.hostDeviceId?.trim() || "";
    if (!statusHostDeviceId || !createdHostDeviceId || statusHostDeviceId !== createdHostDeviceId) {
      failSession(
        "宿主机设备标识校验失败，已终止会话",
        "会话返回的宿主机设备标识缺失或与状态查询不一致，疑似目标主机切换或信令异常，已终止会话。",
        true,
      );
      return;
    }

    const hostFp = normalizeFingerprint(created.hostFingerprint);
    const serverViewerFp = normalizeFingerprint(created.viewerFingerprint);

    if (!hostFp) {
      failSession("宿主机身份无效", "宿主机未返回有效的 DTLS 证书指纹，已中止连接。", true);
      return;
    }
    if (!serverViewerFp || serverViewerFp !== viewerFp) {
      failSession("信令校验失败", "服务端未返回有效或一致的本端证书指纹，疑似信令异常，已中止连接。", true);
      return;
    }

    // 5. 双向指纹固定校验
    const pinKey = lockedHostKey.value || target.value.hostKey;
    const pinned = getPinnedHostFingerprint(pinKey);
    expectedHostPinnedBeforeSession = Boolean(pinned);
    wasHostPinnedAtSessionStart = Boolean(pinned);
    if (pinned && pinned.hostFingerprint !== hostFp) {
      triggerFingerprintMismatch(pinned.hostFingerprint, hostFp, created.sessionId);
      return;
    }

    lockedHostFingerprint.value = hostFp;

    // 查看端本地独立派生并严格核对 6 位短码，缺失或不一致一律 fail-closed 中止
    const derivedCode = await deriveShortCode(hostFp, viewerFp);
    if (generation !== runGeneration) return;
    if (!created.shortCode || created.shortCode.trim() !== derivedCode) {
      failSession("短码核验失败", "服务端未返回有效或一致的 6 位核对短码，疑似信令异常，已中止连接。", true);
      return;
    }
    localShortCode.value = derivedCode;

    if (!wasHostPinnedAtSessionStart && created.state !== "pending") {
      failSession(
        "首次连接需宿主机本机确认",
        "本地尚未固定该宿主机的证书指纹，但服务端未进入首次短码确认流程，已安全中止连接。",
        true,
      );
      return;
    }

    if (created.state === "pending") {
      enteredPendingConfirm = true;
      phase.value = "awaitingConfirm";
      startCountdownTimer(created.expiresAt);
    } else {
      phase.value = "connecting";
      armPostConfirmRelayPolicy(generation);
    }

    // 6. 立即订阅会话事件流（45 秒无字节自动重开）
    openSessionEventStream(created.sessionId, generation);
  } catch (cause) {
    if (generation !== runGeneration) return;
    if (cause instanceof RemoteDesktopApiError && cause.errorCode === "PIN_LOCKED") {
      failSession("无人值守密码已锁定", cause.message, Boolean(activeSessionId));
      return;
    }
    failSession("发起远程连接失败", getApiErrorMessage(cause, "无法建立远程桌面连接，请重试"), Boolean(activeSessionId));
  }
}

async function submitPinProof() {
  if (pinSubmitting.value || !activePinChallenge.value) return;
  const rawPin = pinInput.value.trim();
  if (!isValidUnattendedPin(rawPin)) {
    pinErrorMessage.value = "请输入 6 到 8 位数字密码";
    return;
  }

  const pinKey = lockedHostKey.value || target.value.hostKey;
  const currentPinned = getPinnedHostFingerprint(pinKey);
  if (!wasHostPinnedAtSessionStart || !currentPinned || !lockedHostFingerprint.value) {
    failSession(
      "首次连接需宿主机本机确认",
      "本地尚未固定该宿主机的证书指纹，安全策略禁止在不认识的宿主机上发送无人值守密码。",
      true,
    );
    return;
  }
  if (currentPinned.hostFingerprint !== lockedHostFingerprint.value) {
    triggerFingerprintMismatch(currentPinned.hostFingerprint, lockedHostFingerprint.value, activeSessionId);
    return;
  }

  const generation = runGeneration;
  pinSubmitting.value = true;
  pinErrorMessage.value = "";
  try {
    const proof = await computeUnattendedPinProof({
      pin: rawPin,
      challenge: activePinChallenge.value.challenge,
      saltHex: activePinChallenge.value.saltHex,
      iterations: activePinChallenge.value.iterations,
      viewerFingerprint: localViewerFingerprint.value,
      hostFingerprint: lockedHostFingerprint.value,
    });
    pinInput.value = "";
    if (generation !== runGeneration) return;
    if (!sendControlMessage({ type: "pinProof", proof })) {
      pinSubmitting.value = false;
      pinErrorMessage.value = "控制通道尚未就绪，请稍候重试";
    }
  } catch (cause) {
    pinInput.value = "";
    if (generation !== runGeneration) return;
    pinSubmitting.value = false;
    pinErrorMessage.value = getApiErrorMessage(cause, "计算密码校验失败");
  }
}

function toggleSessionMode() {
  if (phase.value !== "connected" || !controlAllowed.value || hostPausedControl.value) return;
  const nextMode: SessionMode = sessionMode.value === "control" ? "viewOnly" : "control";
  if (nextMode === "viewOnly") {
    remoteInput.sendReleaseAll();
    quickMenuOpen.value = false;
    textPopoverOpen.value = false;
  }
  if (!sendControlMessage({ type: "setMode", mode: nextMode })) {
    toast.warning("控制通道尚未就绪");
    return;
  }
  if (nextMode === "control") {
    stageRef.value?.focus({ preventScroll: true });
  }
}

function applyStreamInfo(video: StreamInfo) {
  streamId.value = video.streamId;
  displayChoices.value = video.displays;
  selectedScreen.value = video.displayId;
  virtualAllowed.value = video.virtualDisplay;
  stats.encoder = video.encoder;
  stats.hardwareEncode = video.hardware;
  stats.captureBackend = video.backend;
  stats.codec = video.codec === "h264" ? "H.264" : video.codec.toUpperCase();
  stats.gpuInput = video.gpuInput;
  minRtp = video.rtpTimestamp ?? null;
}

function toggleScreens() {
  screenMenuOpen.value = !screenMenuOpen.value;
  if (screenMenuOpen.value) {
    quickMenuOpen.value = false;
    textPopoverOpen.value = false;
    sendControlMessage({ type: "listDisplays" });
  }
}

function selectScreen(displayId: string) {
  screenMenuOpen.value = false;
  if (!sendControlMessage({ type: "selectDisplay", displayId })) {
    toast.warning("控制通道尚未就绪");
    return;
  }
  switchingScreen.value = true;
  acknowledgedStream = 0;
  awaitFreshFrame();
}

function useH264() {
  screenMenuOpen.value = false;
  fallbackRequested = sendControlMessage({ type: "preferH264" });
}

function toggleQuickMenu() {
  screenMenuOpen.value = false;
  quickMenuOpen.value = !quickMenuOpen.value;
  if (quickMenuOpen.value) {
    textPopoverOpen.value = false;
    remoteInput.sendReleaseAll();
  }
}

function toggleTextPopover() {
  screenMenuOpen.value = false;
  textPopoverOpen.value = !textPopoverOpen.value;
  if (textPopoverOpen.value) {
    quickMenuOpen.value = false;
    remoteInput.sendReleaseAll();
  }
}

function triggerShortcut(codes: string[]) {
  quickMenuOpen.value = false;
  if (!remoteInput.sendKeyCombo(codes)) {
    toast.warning("输入通道尚未就绪");
    return;
  }
  stageRef.value?.focus({ preventScroll: true });
}

function triggerReleaseAll() {
  quickMenuOpen.value = false;
  remoteInput.sendReleaseAll();
  toast.info("已发送释放全部按键指令");
  stageRef.value?.focus({ preventScroll: true });
}

function submitInjectText() {
  const payload = textToInject.value;
  if (!payload) return;
  if (!remoteInput.sendText(payload)) {
    toast.warning("输入通道尚未就绪");
    return;
  }
  textToInject.value = "";
  textPopoverOpen.value = false;
  stageRef.value?.focus({ preventScroll: true });
}

function toggleScaleMode() {
  scaleMode.value = scaleMode.value === "fit" ? "original" : "fit";
}

async function toggleFullscreen() {
  try {
    if (document.fullscreenElement) {
      await document.exitFullscreen();
    } else if (viewerRootRef.value?.requestFullscreen) {
      await viewerRootRef.value.requestFullscreen();
    }
  } catch {
    toast.warning("当前环境无法切换全屏显示");
  }
}

function onFullscreenChange() {
  isFullscreen.value = Boolean(document.fullscreenElement);
}

function requestKeyframe() {
  if (!sendControlMessage({ type: "requestKeyframe" })) {
    toast.warning("控制通道尚未就绪");
    return;
  }
  toast.info("已请求关键帧刷新");
}

function retryConnection() {
  void startSession();
}

function clearPinnedAndReconnect() {
  clearPinnedHostFingerprint(lockedHostKey.value || target.value.hostKey);
  void startSession();
}

function handleUserDisconnect() {
  teardownSession(true, "userDisconnected");
  closeRemoteDesktopViewer();
}

function handleClose() {
  teardownSession(true, "viewerClosed");
  closeRemoteDesktopViewer();
}

function onPageUnload() {
  teardownSession(true, "pageUnload");
}

onMounted(() => {
  const layer = acquireOverlayZIndex();
  overlayZIndex.value = layer.zIndex;
  releaseOverlayZIndex = layer.release;
  document.addEventListener("fullscreenchange", onFullscreenChange);
  window.addEventListener("pagehide", onPageUnload);
  if (!isLinuxDesktop) {
    void startSession();
  }
});

onBeforeUnmount(() => {
  remoteInput.dispose();
  teardownSession(true, "unmount");
  document.removeEventListener("fullscreenchange", onFullscreenChange);
  window.removeEventListener("pagehide", onPageUnload);
  if (document.fullscreenElement === viewerRootRef.value) {
    void document.exitFullscreen().catch(() => {});
  }
  releaseOverlayZIndex?.();
  releaseOverlayZIndex = undefined;
});
</script>

<style lang="scss" scoped>
.remoteDesktopViewer {
  position: fixed;
  inset: 0;
  display: flex;
  flex-direction: column;
  background: var(--uiTerminalBg);
  color: var(--uiTextPrimary);
  overflow: hidden;

  .toolbarDock {
    position: fixed;
    top: calc(var(--windowInsetTop, 0px) + var(--uiSpace10));
    left: 50%;
    z-index: 20;
    transform: translateX(-50%);
    max-width: calc(100vw - var(--windowInsetLeft, 0px) - var(--windowInsetRight, 0px) - 24px);

    .toolbarRestorePill {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace8);
      height: var(--uiControlSm);
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiGlassMenu);
      box-shadow: var(--uiShadowFloat);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
      cursor: pointer;
      -webkit-backdrop-filter: blur(20px) saturate(160%);
      backdrop-filter: blur(20px) saturate(160%);

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
      }

      .restoreLabel {
        max-width: 240px;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .viewerToolbar {
      display: inline-flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace12);
      padding: var(--uiSpace6) var(--uiSpace8) var(--uiSpace6) var(--uiSpace12);
      border-radius: var(--uiRadiusFull);
      background: var(--uiGlassMenu);
      box-shadow: var(--uiShadowFloat);
      -webkit-backdrop-filter: blur(20px) saturate(160%);
      backdrop-filter: blur(20px) saturate(160%);

      @media (prefers-reduced-transparency: reduce) {
        background: var(--uiBgElevated);
        -webkit-backdrop-filter: none;
        backdrop-filter: none;
      }

      .toolbarLeft {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace8);
        min-width: 0;

        .hostTitle {
          max-width: 180px;
          overflow: hidden;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 600;
          line-height: var(--uiLineBodySm);
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .modeBadge {
          padding: 0 var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandContainer);
          color: var(--uiOnBrandContainer);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          line-height: var(--uiLineCaption);
          white-space: nowrap;

          &.control {
            background: var(--uiSuccessTint);
            color: var(--uiSuccessText);
          }
        }

        .statusText {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          white-space: nowrap;
        }
      }

      .toolbarActions {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);

        .actionLabel {
          white-space: nowrap;
        }

        .toolbarPopoverAnchor {
          position: relative;
          display: inline-flex;

          .toolbarMenu,
          .toolbarPopover {
            position: absolute;
            top: calc(100% + var(--uiSpace8));
            right: 0;
            z-index: 30;
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace6);
            width: 260px;
            padding: var(--uiSpace10);
            border-radius: var(--uiRadiusLg);
            background: var(--uiBgElevated);
            box-shadow: var(--uiShadowFloat);
            color: var(--uiTextPrimary);
          }

          .toolbarPopover {
            width: 300px;
          }

          .screenMenu {
            max-height: min(50dvh, 380px);
            overflow-y: auto;

            button:disabled {
              color: var(--uiTextTertiary);
              cursor: default;
            }
          }

          .toolbarMenuItem {
            display: flex;
            align-items: center;
            width: 100%;
            padding: var(--uiSpace8) var(--uiSpace10);
            border: 0;
            border-radius: var(--uiRadiusMd);
            background: transparent;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
            text-align: left;
            cursor: pointer;

            &:hover {
              background: var(--uiFillSubtle);
            }

            &:focus-visible {
              outline: none;
              background: var(--uiFocusPlate);
            }
          }

          .toolbarMenuHint {
            margin: var(--uiSpace4) 0 0;
            padding-top: var(--uiSpace6);
            border-top: 1px solid var(--uiBorderSubtle);
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
          }

          .textInjectRow {
            display: flex;
            align-items: center;
            gap: var(--uiSpace6);
          }
        }
      }
    }

    .statusDot {
      width: 8px;
      height: 8px;
      flex-shrink: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);

      &.connected {
        background: var(--uiSuccessIcon);
      }

      &.warning {
        background: var(--uiWarningIcon);
      }

      &.danger {
        background: var(--uiDangerIcon);
      }
    }
  }

  .videoStage {
    position: relative;
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    overflow: hidden;
    outline: none;

    &.cursorHidden {
      cursor: none;
    }

    &.pixelExact {
      align-items: flex-start;
      justify-content: flex-start;
      overflow: auto;
    }

    .remoteVideo {
      display: block;
      max-width: 100%;
      max-height: 100%;
      object-fit: contain;
      background: var(--uiTerminalBg);
      user-select: none;

      &.pixelExact {
        max-width: none;
        max-height: none;
        object-fit: fill;
        margin: auto;
      }
    }

    .cursorClip {
      position: absolute;
      top: 0;
      left: 0;
      z-index: 1;
      overflow: hidden;
      pointer-events: none;

      .remoteCursor {
        position: absolute;
        top: 0;
        left: 0;
        display: block;
        max-width: none;
        transform-origin: 0 0;
        will-change: transform;
        user-select: none;
        pointer-events: none;
      }
    }
  }

  .stateBackdrop {
    position: absolute;
    inset: 0;
    z-index: 10;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: calc(var(--windowInsetTop, 0px) + var(--uiSpace48)) var(--uiSpace16) var(--uiSpace24);
    background: var(--uiBgCanvas);
    overflow: auto;

    &.translucent {
      background: var(--uiScrim);
    }

    .stateCard {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--uiSpace12);
      width: min(460px, 100%);
      padding: var(--uiSpace24);
      border-radius: var(--uiRadiusXl);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowModal);
      text-align: center;

      &.compact {
        width: min(400px, 100%);
      }

      .stateTitle {
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontTitle);
        font-weight: 600;
        line-height: var(--uiLineTitle);
        letter-spacing: -0.012em;
        font-variation-settings: "ROND" var(--uiRondTitle);
      }

      .stateDesc {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        overflow-wrap: anywhere;
      }

      .shortCodeBox {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--uiSpace4);
        width: 100%;
        padding: var(--uiSpace16);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);

        .shortCodeCaption {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
        }

        .shortCodeDigits {
          color: var(--uiTextPrimary);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontDisplay);
          font-weight: 600;
          line-height: var(--uiLineDisplay);
          letter-spacing: 0.14em;
          font-variant-numeric: tabular-nums;
          user-select: all;
        }
      }

      .identitySummary,
      .fingerprintDiff {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace8);
        width: 100%;
        margin: 0;
        padding: var(--uiSpace12) var(--uiSpace16);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        text-align: left;

        > div {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace12);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);

          dt {
            flex-shrink: 0;
            color: var(--uiTextTertiary);
          }

          dd {
            margin: 0;
            min-width: 0;
            color: var(--uiTextPrimary);
            text-align: right;
            overflow-wrap: anywhere;

            code {
              font-family: var(--uiFontMono);
              user-select: text;
            }
          }
        }
      }

      .stateActions {
        display: flex;
        flex-direction: column;
        align-items: stretch;
        gap: var(--uiSpace8);
        width: 100%;
        margin-top: var(--uiSpace8);

        :deep(.actionButton) {
          width: 100%;
        }
      }

      .pinEntryBox {
        width: 100%;
      }
    }
  }

  .statsDock {
    position: fixed;
    top: calc(var(--windowInsetTop, 0px) + var(--uiSpace64));
    right: var(--uiSpace16);
    z-index: 25;
  }
}

.statsFade-enter-active {
  transition:
    opacity var(--uiDurationBase) var(--uiEaseEnter),
    transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
}

.statsFade-leave-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit);
}

.statsFade-enter-from {
  opacity: 0;
  transform: translateY(-6px);
}

.statsFade-leave-to {
  opacity: 0;
}

@media (max-width: 640px) {
  .remoteDesktopViewer .toolbarDock .viewerToolbar {
    border-radius: var(--uiRadiusLg);

    .toolbarLeft .statusText,
    .toolbarActions .actionLabel {
      display: none;
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .statsFade-enter-active,
  .statsFade-leave-active {
    transition: none;
  }

  .statsFade-enter-from {
    transform: none;
  }
}
</style>
