<template>
  <div class="deviceLink" :aria-busy="loading">
    <loadingMask :loading="loading" />
    <div class="settingRow" aria-labelledby="linkModesTitle">
      <div class="settingRowText">
        <div id="linkModesTitle" class="settingRowTitle">两种连接方式</div>
        <ul class="settingRowDesc modeList">
          <li>账号接力：登录同一账号即可连接，内网直连、外出走云端中继；只能用账号站点模型。</li>
          <li>配对连接：同一 Wi-Fi 或自部署公网 HTTPS，扫码配对；可用自定义模型，已登录时也可用账号模型。未登录时只能用这种方式。</li>
          <li>两种都可用时，优先配对连接。</li>
        </ul>
      </div>
    </div>

    <template v-if="isRemoteConnection">
      <div class="settingRow" aria-label="当前连接设备">
        <div class="settingRowText">
          <div class="settingRowTitle">{{ mobileConnection.name || "Coda Bot" }}</div>
          <div class="settingRowDesc">
            <template v-if="mobileConnection.kind === 'relay'">
              {{ mobileConnection.transport === 'lan' ? `账号接力 · 内网直连（${mobileConnection.url}）· 仅账号站点模型` : '账号接力 · 云端中继 · 仅账号站点模型' }}
            </template>
            <template v-else>
              配对连接（<code dir="ltr">{{ mobileConnection.url }}</code>）· 可用自定义模型与账号模型
            </template>
          </div>
          <div v-if="mobileConnection.primaryDirectory" class="settingRowDesc">
            主工作区目录：<code dir="ltr">{{ mobileConnection.primaryDirectory }}</code>
          </div>
        </div>
        <div class="settingRowControl">
          <span class="settingTag">{{ mobileConnectionLabel }}</span>
          <actionButton
            v-if="mobileConnection.kind === 'relay' && mobileConnection.pairedConnection"
            variant="secondary"
            size="medium"
            compactTouch
            :loading="saving"
            @click="reconnectSavedDirect"
          >
            切换为配对连接
          </actionButton>
          <actionButton variant="ink" size="medium" compactTouch :loading="saving" @click="disconnectRemote(false)">断开并独立运行</actionButton>
          <actionButton
            v-if="mobileConnection.kind !== 'relay' || mobileConnection.pairedConnection"
            variant="danger"
            size="medium"
            compactTouch
            :loading="saving"
            @click="disconnectRemote(true)"
          >
            <icon-trash v-if="!saving" :size="16" aria-hidden="true" />
            <span>清除配对记录并断开</span>
          </actionButton>
        </div>
      </div>

      <div v-if="onlinePeerDevices.length" class="settingRow" aria-label="切换为同账号接力">
        <div class="settingRowText">
          <div class="settingRowTitle">切换到账号接力</div>
          <div class="settingRowDesc">切换后只能用账号站点模型。</div>
        </div>
        <div class="settingRowControl">
          <actionButton
            v-for="peer in onlinePeerDevices"
            :key="peer.deviceId"
            variant="ink"
            compactTouch
            :loading="connectingPeerId === peer.deviceId"
            :disabled="saving || Boolean(connectingPeerId)"
            @click="connectPeerDevice(peer)"
          >
            {{ peer.primary ? `接力主工作区「${peer.name}」` : `接力「${peer.name}」` }}
          </actionButton>
        </div>
      </div>

      <inlineAlert v-if="mobileConnectionVersionWarning" :title="mobileConnectionVersionWarning" type="warning" showIcon />
      <inlineAlert v-if="error" :title="error" type="error" showIcon />
    </template>
    <template v-else>
      <template v-if="hostCapabilities.desktopAccount">
        <div class="settingSubTitle">账号接力</div>
        <div class="settingRow" aria-labelledby="primaryWorkspaceTitle">
          <div class="settingRowText">
            <div id="primaryWorkspaceTitle" class="settingRowTitle">设为主工作区</div>
            <div class="settingRowDesc">没有配对连接时，同账号的其他设备默认接力到本机。</div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="relay?.primaryWorkspace ?? false"
              :loading="relaySaving"
              :disabled="!relay"
              aria-label="设为主工作区"
              @change="value => savePrimaryWorkspace(value)"
            />
          </div>
        </div>

        <div class="settingRow" aria-labelledby="primaryDirectoryTitle">
          <div class="settingRowText">
            <div id="primaryDirectoryTitle" class="settingRowTitle">主工作区目录</div>
            <div class="settingRowDesc">
              <template v-if="relay?.primaryDirectory">
                <code class="codeText" dir="ltr">{{ relay.primaryDirectory }}</code>
              </template>
              <template v-else>
                未指定，默认同步本机 Coda 会话与最近项目
              </template>
            </div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :loading="relaySaving || selecting" :disabled="!relay || busy" @click="choosePrimaryDirectory">
              <icon-folder-plus v-if="!(relaySaving || selecting)" :size="16" aria-hidden="true" />
              <span>{{ relay?.primaryDirectory ? "更换目录" : "选择目录" }}</span>
            </actionButton>
            <actionButton v-if="relay?.primaryDirectory" size="medium" compactTouch :disabled="relaySaving || busy" @click="clearPrimaryDirectory">清除</actionButton>
          </div>
        </div>

        <div class="settingRow" aria-labelledby="cloudRelayTitle">
          <div class="settingRowText">
            <div id="cloudRelayTitle" class="settingRowTitle">默认开启接力</div>
            <div class="settingRowDesc">
              {{ relay?.primaryWorkspace ? "主工作区会保持接力开启。" : "登录后自动开启，线上 Web、手机和同账号设备可接力访问本机。" }}
            </div>
            <div v-if="relay" class="settingRowDesc" aria-live="polite">{{ relayStateText }}</div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="(relay?.autoStart || relay?.primaryWorkspace) ?? false"
              :loading="relaySaving"
              :disabled="!relay || relay.primaryWorkspace"
              aria-label="默认开启接力"
              @change="value => saveRelay(value)"
            />
          </div>
        </div>

        <div v-if="peerDevices.length || accountClients.length" class="settingRow" aria-labelledby="peerDevicesTitle">
          <div class="settingRowText">
            <div id="peerDevicesTitle" class="settingRowTitle">同账号设备</div>
            <div class="settingRowDesc">同一账号下的电脑、服务器与手机；电脑之间可一键接力。</div>
          </div>
          <div class="settingRowControl">
            <actionButton class="compactIconButton" variant="secondary" compactTouch :disabled="busy" @click="loadRelay">
              <icon-refresh :size="14" aria-hidden="true" />
              <span>刷新</span>
            </actionButton>
          </div>
        </div>
        <div v-for="peer in peerDevices" :key="`peer-${peer.deviceId}`" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">
              {{ peer.name }}
              <span v-if="peer.primary" class="settingTag">主工作区</span>
            </div>
            <div class="settingRowDesc">
              {{ peer.online ? "在线" : "离线" }} · v{{ peer.appVersion || "未知" }}{{ peer.lanAddresses?.length ? ` · 内网 ${peer.lanAddresses[0]}` : "" }}
              <template v-if="peer.primaryDirectory"> · 目录 <code class="codeText" dir="ltr">{{ peer.primaryDirectory }}</code></template>
            </div>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">{{ peer.online ? "在线" : "离线" }}</span>
            <actionButton
              variant="ink"
              compactTouch
              :loading="connectingPeerId === peer.deviceId"
              :disabled="busy || !peer.online || Boolean(connectingPeerId)"
              @click="connectPeerDevice(peer)"
            >
              {{ peer.primary ? "同步主工作区" : "接力连接" }}
            </actionButton>
          </div>
        </div>
        <div v-for="client in accountClients" :key="`client-${client.id}`" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">{{ client.name }}</div>
            <div class="settingRowDesc">
              {{ client.platform === "mobile" ? "手机" : client.platform }} · v{{ client.appVersion || "未知" }} ·
              <template v-if="!client.online">离线（上次记录）</template>
              <template v-else-if="client.connectedDeviceId === relay?.deviceId && (client.transport === 'lan' || relay?.connected)">
                {{ client.transport === "lan" ? "正在接力本机（内网直连）" : "正在接力本机（云端中继）" }}
              </template>
              <template v-else-if="client.connectedDeviceName">
                上次连接 {{ client.connectedDeviceName }}
              </template>
              <template v-else>
                在线
              </template>
            </div>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">{{ !client.online ? "离线" : client.connectedDeviceId === relay?.deviceId && (client.transport === 'lan' || relay?.connected) ? "接力中" : "在线" }}</span>
          </div>
        </div>
      </template>

      <template v-if="isDesktop">
        <div class="settingSubTitle">后台常驻</div>
        <div class="settingRow" aria-labelledby="autoStartTitle">
          <div class="settingRowText">
            <div id="autoStartTitle" class="settingRowTitle">开机自动启动</div>
            <div class="settingRowDesc">
              {{ startup?.supported === false ? "当前运行环境不支持开机自启。" : "登录系统后自动启动本机应用，便于跨端接力随时在线。" }}
            </div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="startup?.autoStart ?? false"
              :loading="startupSaving"
              :disabled="!startup || !startup.supported"
              aria-label="开机自动启动"
              @change="value => saveStartup({ autoStart: value })"
            />
          </div>
        </div>

        <div class="settingRow" aria-labelledby="startHiddenTitle">
          <div class="settingRowText">
            <div id="startHiddenTitle" class="settingRowTitle">无窗启动（仅托盘）</div>
            <div class="settingRowDesc">启动时不自动弹出主窗口，只保留系统托盘图标；接力照常在线，可随时从托盘打开。</div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="startup?.startHidden ?? false"
              :loading="startupSaving"
              :disabled="!startup"
              aria-label="无窗启动（仅托盘）"
              @change="value => saveStartup({ startHidden: value })"
            />
          </div>
        </div>
      </template>

      <div v-if="hostCapabilities.desktopAccount || isDesktop" class="settingSubTitle">配对连接</div>

      <div v-if="mobileConnection.pairedConnection" class="settingRow" aria-label="已保存的配对连接">
        <div class="settingRowText">
          <div class="settingRowTitle">已保存的配对：{{ mobileConnection.pairedConnection.name }}</div>
          <div class="settingRowDesc">
            {{ mobileConnection.pairedConnection.isPublic ? "公网 HTTPS" : "同一 Wi-Fi" }}（<code dir="ltr">{{ mobileConnection.pairedConnection.url }}</code>）· 优先于账号接力，清除后改用账号接力。
          </div>
          <div v-if="mobileConnection.pairedConnection.shortFingerprint" class="settingRowDesc">
            证书核对码：<code dir="ltr">{{ mobileConnection.pairedConnection.shortFingerprint }}</code>
          </div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="ink" compactTouch :loading="saving" :disabled="busy" @click="reconnectSavedDirect">
            恢复连接
          </actionButton>
          <actionButton class="compactIconButton" variant="danger" compactTouch :loading="saving" :disabled="busy" @click="clearSavedDirectRecord">
            <icon-trash v-if="!saving" :size="14" aria-hidden="true" />
            <span>清除配对记录</span>
          </actionButton>
        </div>
      </div>

      <div class="settingRow" aria-labelledby="deviceLinkTitle">
        <div class="settingRowText">
          <div id="deviceLinkTitle" class="settingRowTitle">允许其他设备配对连接</div>
          <div class="settingRowDesc">扫码或输入 12 位配对码，经同一 Wi-Fi 或公网 HTTPS 直连本机。</div>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="form.enabled" :disabled="busy || !status" aria-label="允许其他设备连接" @change="value => saveConfig(value)" />
        </div>
      </div>

      <template v-if="status?.enabled">
        <div class="settingSubTitle">连接新设备</div>
        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">网络</div>
            <div class="settingRowDesc">{{ addressMode === 'lan' ? '在局域网内直接配对。' : '经反向代理或公网 HTTPS 地址配对。' }}</div>
          </div>
          <div class="settingRowControl">
            <segmentedRadio v-model="addressMode" :options="addressModeOptions" :disabled="busy || !status" aria-label="连接方式" />
          </div>
        </div>
        <div v-if="addressMode === 'public'" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">公网 HTTPS 地址</div>
            <div class="settingRowDesc">转发到互联端口 {{ form.port }}，保存后生成配对码。</div>
          </div>
          <div class="settingRowControl">
            <textInput v-model="form.publicUrl" class="urlInput" dir="ltr" :disabled="busy || !status" placeholder="https://coda.example.com" aria-label="公网 HTTPS 地址" />
            <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="busy || !status || form.publicUrl.trim() === status.publicUrl" @click="saveConfig()">保存地址</actionButton>
          </div>
        </div>
        <div class="settingRow" aria-labelledby="pairingTitle">
          <div class="settingRowText">
            <div id="pairingTitle" class="settingRowTitle">配对码</div>
            <div class="settingRowDesc">{{ addressMode === 'lan' ? '在同一 Wi-Fi 下扫码或输入配对码。' : '扫码或输入配对码。' }}</div>
            <div v-if="generating" class="settingRowDesc" role="status">正在准备二维码…</div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :loading="generating" :disabled="busy || !pairingUrl" @click="generatePairing">
              <icon-qrcode v-if="!generating" :size="16" aria-hidden="true" />
              <span>{{ pairing ? "刷新二维码" : pairedSuccessfully ? "连接另一个设备" : "生成二维码" }}</span>
            </actionButton>
          </div>
          <div v-if="pairing" class="pairingBody">
            <div class="pairingCode">
              <qrCode :value="pairing.qrCode" :size="160" />
            </div>
            <div v-if="pairing.manualCode" class="manualList">
              <div class="manualItem">
                <div class="settingRowText">
                  <div class="settingRowDesc">连接地址</div>
                  <code class="codeText" dir="ltr">{{ pairing.url }}</code>
                </div>
                <actionButton size="medium" compactTouch aria-label="复制地址" @click="copyConnectionInfo(pairing.url)">复制</actionButton>
              </div>
              <div class="manualItem">
                <div class="settingRowText">
                  <div class="settingRowDesc">12 位配对码</div>
                  <code class="manualCode" dir="ltr">{{ formattedManualCode }}</code>
                </div>
                <actionButton size="medium" compactTouch aria-label="复制配对码" @click="copyConnectionInfo(formattedManualCode)">复制</actionButton>
              </div>
              <div v-if="pairing.shortFingerprint" class="manualItem">
                <div class="settingRowText">
                  <div class="settingRowDesc">证书核对码（应与对方显示一致）</div>
                  <code class="codeText" dir="ltr">{{ pairing.shortFingerprint }}</code>
                </div>
                <actionButton size="medium" compactTouch aria-label="复制证书核对码" @click="copyConnectionInfo(pairing.shortFingerprint)">复制</actionButton>
              </div>
            </div>
          </div>
        </div>
        <inlineAlert v-if="!pairing && !generating && pairingNotice" :title="pairingNotice" :type="pairedSuccessfully && pairedDevice?.online ? 'success' : 'info'" showIcon />
        <inlineAlert v-else-if="!pairing && !generating && !pairingUrl" :title="addressMode === 'lan' ? '未找到可用的 Wi-Fi 地址，请检查网络或在高级选项中切换连接方式。' : '请在高级选项中填写公网地址。'" type="warning" showIcon />

        <div class="settingSubTitle">已连接设备</div>
        <div class="settingRow" aria-labelledby="linkedDevicesTitle">
          <div class="settingRowText">
            <div id="linkedDevicesTitle" class="settingRowTitle">设备连接状态</div>
            <div v-if="!status.devices.length" class="settingRowDesc">等待设备连接</div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :disabled="busy" aria-label="刷新设备连接状态" @click="loadStatus(false, true)">
              <icon-refresh :size="16" aria-hidden="true" />
              <span>刷新</span>
            </actionButton>
          </div>
        </div>
        <div v-for="device in status.devices" :key="device.id" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">{{ device.name }}</div>
            <div v-if="device.online && getDeviceVersionWarning(status.appVersion, device.appVersion)" class="settingRowDesc warningText" role="alert">
              {{ getDeviceVersionWarning(status.appVersion, device.appVersion) }}
            </div>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">{{ device.online ? "已连接" : "离线" }}</span>
            <actionButton variant="danger" size="medium" compactTouch :disabled="busy" @click="revokeDevice(device.id)">
              <icon-trash :size="16" aria-hidden="true" />
              <span>撤销</span>
            </actionButton>
          </div>
        </div>
      </template>

      <inlineAlert v-if="error" :title="error" type="error" showIcon />
      <div v-if="!status && !loading" class="settingRow">
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch @click="loadStatus()">
            <icon-refresh :size="16" aria-hidden="true" />
            <span>重新加载</span>
          </actionButton>
        </div>
      </div>

      <div
        class="settingRow clickable"
        role="button"
        tabindex="0"
        :aria-expanded="advancedOpen"
        @click="advancedOpen = !advancedOpen"
        @keydown.enter.prevent="advancedOpen = !advancedOpen"
        @keydown.space.prevent="advancedOpen = !advancedOpen">
        <div class="settingRowText">
          <div class="settingRowTitle">高级选项</div>
        </div>
        <div class="settingRowControl">
          <icon-chevron-right class="chevronIcon" :class="{ expanded: advancedOpen }" :size="14" aria-hidden="true" />
        </div>
      </div>

      <template v-if="advancedOpen">
        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">连接方式</div>
          </div>
          <div class="settingRowControl">
            <segmentedRadio v-model="addressMode" :options="addressModeOptions" :disabled="busy || !status" aria-label="连接方式" />
          </div>
        </div>

        <div v-if="addressMode === 'lan'" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">电脑地址</div>
          </div>
          <div class="settingRowControl">
            <selectBox
              v-if="(status?.addresses.length ?? 0) > 1"
              :modelValue="selectedAddress"
              class="addressSelect"
              :disabled="busy || !status"
              aria-label="局域网地址"
              @update:modelValue="value => (selectedAddress = String(value))">
              <selectOption v-for="address in status?.addresses ?? []" :key="address" :label="address" :value="address" />
            </selectBox>
            <code v-else class="codeText" dir="ltr">{{ selectedAddress || "未找到可用地址" }}</code>
          </div>
        </div>

        <div v-if="addressMode === 'public'" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">公网 HTTPS 地址</div>
            <div class="settingRowDesc">需转发到下方互联端口并保留请求路径。</div>
          </div>
          <div class="settingRowControl">
            <textInput v-model="form.publicUrl" class="urlInput" dir="ltr" :disabled="busy || !status" placeholder="https://coda.example.com" aria-label="公网 HTTPS 地址" />
          </div>
        </div>

        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">互联端口</div>
          </div>
          <div class="settingRowControl">
            <numberInput v-model="form.port" :min="1" :max="65535" :precision="0" controlsPosition="right" :disabled="busy || !status" aria-label="互联端口" />
          </div>
        </div>

        <div class="settingRow" aria-labelledby="sharedDirectoriesTitle">
          <div class="settingRowText">
            <div id="sharedDirectoriesTitle" class="settingRowTitle">共享工作目录</div>
            <div class="settingRowDesc">连接设备可访问这些目录及服务器自带工作区。</div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :disabled="busy || !status" @click="addDirectory">
              <icon-folder-plus :size="16" aria-hidden="true" />
              <span>添加目录</span>
            </actionButton>
          </div>
          <div v-if="form.directories.length" class="directoryList">
            <span v-for="directory in form.directories" :key="directory" class="directoryChip" :title="directory">
              <span class="directoryPath" dir="ltr">{{ directory }}</span>
              <button
                v-if="!busy"
                type="button"
                class="directoryRemove"
                :aria-label="`移除目录 ${directory}`"
                @click="removeDirectory(directory)">
                <icon-x :size="14" aria-hidden="true" />
              </button>
            </span>
          </div>
        </div>

        <div class="settingRow">
          <div class="settingRowControl">
            <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="busy || !status || !dirty" @click="saveConfig()">保存修改</actionButton>
          </div>
        </div>
      </template>

      <workspacePicker ref="directoryPicker" hideTrigger />
    </template>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { msg, translate, type MessageDescriptor } from "@coda/i18n/vue";
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import numberInput from "@/components/ui/numberInput.vue";
import segmentedRadio, { type SegmentedRadioOption } from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import qrCode from "@/components/qrCode.vue";
import { IconChevronRight, IconFolderPlus, IconQrcode, IconRefresh, IconTrash, IconX } from "@tabler/icons-vue";
import { useWorkspaceStore } from "@/stores/workspace";
import workspacePicker from "@/components/workspacePicker.vue";
import { writeClipboardText } from "@/lib/clipboard";
import {
  changeDeviceConnection,
  deviceHubEnabled,
  fetchAccountDevices,
  getDeviceVersionWarning,
  mobileConnection,
  mobileConnectionLabel,
  mobileConnectionVersionWarning,
  type AccountRelayClient,
  type AccountRelayDevice,
} from "@/lib/mobile";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { hostCapabilities } from "@/lib/host";
import { patchLocalSettings } from "@/stores/settings";

type LinkStatus = { enabled: boolean; hubEnabled?: boolean; initialized: boolean; pairingAvailable: boolean; lastPairedDeviceId?: string; deviceId?: string; port: number; addresses: string[]; publicUrl: string; fingerprint?: string; shortFingerprint?: string; directories: string[]; appVersion?: string; devices: { id: string; name: string; online: boolean; lastSeen?: number; appVersion?: string }[] };
type Pairing = { qrCode: string; manualCode: string; url: string; fingerprint?: string; shortFingerprint?: string };
type ApiResponse<T> = { code: number; data: T; message?: string };

const props = withDefaults(defineProps<{ visible?: boolean }>(), { visible: true });
const workspaceStore = useWorkspaceStore();
const headers = { "x-coda-mobile-link": "1" };
const status = ref<LinkStatus>();
const form = reactive({ enabled: false, port: 43123, publicUrl: "", directories: [] as string[] });
const directoryPicker = ref<InstanceType<typeof workspacePicker>>();
const addressModeOptions: readonly SegmentedRadioOption<"lan" | "public">[] = [
  { value: "lan", label: "同一 Wi-Fi" },
  { value: "public", label: "公网连接" },
];
const addressMode = ref<"lan" | "public">("lan");
const selectedAddress = ref("");
const advancedOpen = ref(false);
const pairing = ref<Pairing>();
const formattedManualCode = computed(() => (pairing.value?.manualCode ?? "").replace(/(\d{4})(?=\d)/g, "$1 "));
const pairingMessage = ref<string | MessageDescriptor>("");
const pairedSuccessfully = ref(false);
const pairingFinished = ref(false);
const pairedDevice = computed(() => {
  const pairedId = status.value?.lastPairedDeviceId;
  if (pairedId) return status.value?.devices.find(device => device.id === pairedId);
  return status.value?.devices.find(device => !pairingDeviceIds.has(device.id));
});
const pairingNotice = computed(() => {
  if (!pairedSuccessfully.value) return translate(pairingMessage.value);
  if (pairedDevice.value?.online) return translate("设备已连接");
  return pairedDevice.value?.lastSeen !== undefined ? translate("设备连接已断开") : translate("配对成功，等待设备连接");
});
const error = ref("");
const loading = ref(false);
const saving = ref(false);
const generating = ref(false);
const revoking = ref(false);
const selecting = ref(false);
const busy = computed(() => loading.value || saving.value || generating.value || revoking.value || selecting.value);
const pairingUrl = computed(() => addressMode.value === "public" ? status.value?.publicUrl ?? "" : selectedAddress.value);
const dirty = computed(() => !!status.value && (!status.value.initialized || form.enabled !== (status.value.hubEnabled ?? status.value.enabled) || form.port !== status.value.port
  || form.publicUrl.trim() !== status.value.publicUrl || JSON.stringify(form.directories) !== JSON.stringify(status.value.directories)));
let readController: AbortController | undefined;
let pairingController: AbortController | undefined;
let autoPairingUrl = "";
let pairingDeviceIds = new Set<string>();
let polling = false;
let timer: ReturnType<typeof setInterval> | undefined;

// 云端接力与同账号主工作区设置。
type RelayStatus = {
  autoStart: boolean;
  primaryWorkspace: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  enabled: boolean;
  connected: boolean;
  deviceId: string;
  deviceName: string;
  error: string;
  latencyMs: number | null;
  clients?: { id: string; name: string; platform: string; appVersion: string; channel: "lan" | "cloud"; lastSeenAt: number }[];
};
const desktopHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

type StartupStatus = {
  supported: boolean;
  autoStart: boolean;
  startHidden: boolean;
};
const startup = ref<StartupStatus>();
const startupSaving = ref(false);

async function loadStartup() {
  if (!isDesktop || isRemoteConnection) return;
  try {
    const { data } = await axios.get<ApiResponse<StartupStatus>>("/api/desktop/startup", { headers: desktopHeaders });
    if (data.code !== 200 || !data.data) return;
    startup.value = data.data;
    patchLocalSettings({
      deviceLink: {
        autoStart: data.data.autoStart,
        startHidden: data.data.startHidden,
      },
    });
  } catch {}
}

async function saveStartup(patch: { autoStart?: boolean; startHidden?: boolean }) {
  if (!isDesktop || isRemoteConnection || startupSaving.value) return;
  startupSaving.value = true;
  try {
    const { data } = await axios.post<ApiResponse<StartupStatus>>("/api/desktop/startup", patch, { headers: desktopHeaders });
    if (data.code !== 200 || !data.data) throw new Error(data.message || "保存后台常驻设置失败");
    startup.value = data.data;
    patchLocalSettings({
      deviceLink: {
        autoStart: data.data.autoStart,
        startHidden: data.data.startHidden,
      },
    });
  } catch (cause) {
    toast.error(errorMessage(cause));
  } finally {
    startupSaving.value = false;
  }
}

const relay = ref<RelayStatus>();
const relaySaving = ref(false);
const peerDevices = ref<AccountRelayDevice[]>([]);
const accountClients = ref<AccountRelayClient[]>([]);
const connectingPeerId = ref("");
const onlinePeerDevices = computed(() => peerDevices.value.filter(item => item.online));
const relayStateText = computed(() => {
  const value = relay.value;
  if (!value) return "";
  const lanHint = value.lanAddresses?.length ? ` · 内网接力地址 ${value.lanAddresses[0]}` : "";
  if (!value.connected) return value.error ? `未连接接力服务：${value.error}${lanHint}` : `正在连接接力服务…${lanHint}`;
  const latency = value.latencyMs === null ? "" : ` · 往返 ${value.latencyMs} 毫秒`;
  if (!value.enabled) return `已连接，接力未开启（${value.deviceName}）${latency}${lanHint}`;
  return `接力已开启（${value.deviceName}）${latency}${lanHint}`;
});
let relayTimer: ReturnType<typeof setInterval> | undefined;

async function loadRelay() {
  if (!hostCapabilities.desktopAccount) return;
  const [relayRes, devicesRes] = await Promise.allSettled([
    isRemoteConnection ? Promise.reject(new Error("remote")) : axios.get<ApiResponse<RelayStatus>>("/api/desktop/relay/status", { headers: desktopHeaders }),
    fetchAccountDevices(),
  ]);
  if (relayRes.status === "fulfilled") relay.value = relayRes.value.data.data;
  if (devicesRes.status === "fulfilled") {
    peerDevices.value = devicesRes.value.devices.filter(
      item => !(mobileConnection.value.kind === "relay" && mobileConnection.value.deviceId === item.deviceId),
    );
    accountClients.value = devicesRes.value.clients ?? [];
  }
}

async function updateRelayConfig(patch: { autoStart?: boolean; primaryWorkspace?: boolean; primaryDirectory?: string }) {
  relaySaving.value = true;
  try {
    relay.value = (await axios.post<ApiResponse<RelayStatus>>("/api/desktop/relay/config", patch, { headers: desktopHeaders })).data.data;
  } catch (cause) {
    toast.error(errorMessage(cause));
  } finally {
    relaySaving.value = false;
  }
}

async function saveRelay(autoStart: boolean) {
  await updateRelayConfig({ autoStart });
}

async function savePrimaryWorkspace(primaryWorkspace: boolean) {
  const defaultDir = primaryWorkspace && !relay.value?.primaryDirectory && workspaceStore.project?.directory
    ? workspaceStore.project.directory
    : undefined;
  await updateRelayConfig({
    primaryWorkspace,
    ...(defaultDir ? { primaryDirectory: defaultDir } : {}),
  });
}

async function choosePrimaryDirectory() {
  if (busy.value || relaySaving.value) return;
  selecting.value = true;
  try {
    const directory = await directoryPicker.value?.chooseDirectory();
    if (directory) await updateRelayConfig({ primaryDirectory: directory, primaryWorkspace: true });
  } finally {
    selecting.value = false;
  }
}

async function clearPrimaryDirectory() {
  await updateRelayConfig({ primaryDirectory: "" });
}

async function connectPeerDevice(peer: AccountRelayDevice) {
  if (connectingPeerId.value || busy.value) return;
  connectingPeerId.value = peer.deviceId;
  try {
    await changeDeviceConnection("connect", { deviceId: peer.deviceId });
  } catch (cause) {
    connectingPeerId.value = "";
    toast.error(errorMessage(cause));
  }
}

onMounted(() => {
  void loadRelay().catch(() => {});
  if (hostCapabilities.desktopAccount) relayTimer = setInterval(() => { void loadRelay().catch(() => {}); }, 5000);
});
onBeforeUnmount(() => clearInterval(relayTimer));

function errorMessage(cause: unknown) {
  return axios.isAxiosError<{ message?: string }>(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "操作失败，请重试";
}

async function copyConnectionInfo(value: string) {
  try {
    await writeClipboardText(value);
    toast.success("已复制");
  } catch {
    toast.error("复制失败，请手动选择并复制");
  }
}

async function disconnectRemote(clearSavedDirect = false) {
  if (saving.value) return;
  saving.value = true;
  error.value = "";
  try {
    await changeDeviceConnection("disconnect", clearSavedDirect ? { clearSavedDirect: true } : undefined);
  } catch (cause) {
    error.value = errorMessage(cause);
    saving.value = false;
  }
}

async function reconnectSavedDirect() {
  if (saving.value) return;
  saving.value = true;
  error.value = "";
  try {
    await changeDeviceConnection("connect", { useSavedDirect: true });
  } catch (cause) {
    error.value = errorMessage(cause);
    toast.error(error.value);
    saving.value = false;
  }
}

async function clearSavedDirectRecord() {
  if (saving.value) return;
  saving.value = true;
  error.value = "";
  try {
    await axios.post("/api/connection/disconnect", { clearSavedDirect: true }, { headers: { "x-coda-workspace": "1" } });
    mobileConnection.value = { ...mobileConnection.value, pairedConnection: null };
    toast.success("已清除配对记录，登录后默认使用账号接力");
  } catch (cause) {
    error.value = errorMessage(cause);
    toast.error(error.value);
  } finally {
    saving.value = false;
  }
}

async function loadStatus(resetForm = true, quiet = false) {
  if (isRemoteConnection) return;
  if (quiet && (busy.value || polling || !props.visible || document.hidden)) return;
  readController?.abort();
  const request = new AbortController();
  readController = request;
  polling = quiet;
  if (!quiet) {
    loading.value = true;
    error.value = "";
  }
  try {
    const { data } = await axios.get<ApiResponse<LinkStatus>>("/api/mobileLink/status", { headers, signal: request.signal, timeout: 8000 });
    if (request.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "读取互联状态失败");
    const preserveForm = quiet || !resetForm && dirty.value;
    const hasPairedMatch = (next: LinkStatus) => Boolean(
      (next.lastPairedDeviceId && next.devices.some(device => device.id === next.lastPairedDeviceId)) ||
      next.devices.some(device => !pairingDeviceIds.has(device.id)),
    );
    if (pairing.value && !data.data.pairingAvailable) {
      pairedSuccessfully.value = hasPairedMatch(data.data);
      pairingMessage.value = pairedSuccessfully.value ? "" : msg`二维码已更新，请重新生成。`;
      pairingFinished.value = true;
      pairing.value = undefined;
    }
    if (pairedSuccessfully.value && !hasPairedMatch(data.data)) {
      pairedSuccessfully.value = false;
      pairingMessage.value = msg`设备授权已撤销，可重新生成二维码。`;
    }
    status.value = data.data;
    deviceHubEnabled.value = data.data.hubEnabled ?? data.data.enabled;
    if (!preserveForm) {
      Object.assign(form, {
        enabled: data.data.hubEnabled ?? data.data.enabled, port: data.data.port, publicUrl: data.data.publicUrl,
        directories: data.data.initialized === false ? [...new Set(workspaceStore.projectList.map(project => project.directory))] : [...data.data.directories],
      });
      if (data.data.publicUrl && !data.data.addresses.length) {
        addressMode.value = "public";
      }
    }
    if (!data.data.addresses.includes(selectedAddress.value)) selectedAddress.value = data.data.addresses[0] ?? "";
    if (!data.data.enabled) pairing.value = undefined;
    if (!quiet && !pairing.value && !pairingFinished.value) autoPairingUrl = "";
    return true;
  } catch (cause) {
    if (!request.signal.aborted) {
      if (!quiet) error.value = errorMessage(cause);
      else if (status.value) status.value = { ...status.value, devices: status.value.devices.map(device => ({ ...device, online: false })) };
    }
  } finally {
    if (readController === request) {
      loading.value = false;
      polling = false;
    }
  }
}

async function saveConfig(enabled = form.enabled) {
  if (isRemoteConnection || busy.value || !status.value) return;
  form.enabled = enabled;
  saving.value = true;
  error.value = "";
  try {
    if (!Number.isInteger(form.port) || form.port < 1 || form.port > 65535) throw new Error("请输入 1–65535 之间的端口");
    const { data } = await axios.put<ApiResponse<LinkStatus>>("/api/mobileLink/config", { ...form, publicUrl: form.publicUrl.trim() }, { headers });
    if (data.code !== 200) throw new Error(data.message || "保存配置失败");
    deviceHubEnabled.value = data.data.hubEnabled ?? data.data.enabled;
    pairing.value = undefined;
    pairingMessage.value = "";
    pairedSuccessfully.value = pairingFinished.value = false;
    autoPairingUrl = "";
    if (await loadStatus()) toast.success("互联配置已保存");
  } catch (cause) {
    form.enabled = status.value.hubEnabled ?? status.value.enabled;
    error.value = errorMessage(cause);
  } finally {
    saving.value = false;
  }
}

async function addDirectory() {
  if (busy.value) return;
  selecting.value = true;
  try {
    const directory = await directoryPicker.value?.chooseDirectory();
    if (directory && !form.directories.includes(directory)) form.directories.push(directory);
  } finally {
    selecting.value = false;
  }
}

function removeDirectory(directory: string) {
  if (!busy.value) form.directories = form.directories.filter(item => item !== directory);
}

async function generatePairing() {
  if (busy.value || !props.visible || !status.value?.enabled || !pairingUrl.value) return;
  const url = pairingUrl.value;
  if (polling) readController?.abort();
  autoPairingUrl = url;
  const request = new AbortController();
  pairingController = request;
  generating.value = true;
  pairing.value = undefined;
  pairingMessage.value = "";
  pairedSuccessfully.value = pairingFinished.value = false;
  error.value = "";
  try {
    const { data } = await axios.post<ApiResponse<Pairing>>("/api/mobileLink/pairing", { url }, { headers, signal: request.signal });
    if (request.signal.aborted || !props.visible || url !== pairingUrl.value) return;
    if (data.code !== 200) throw new Error(data.message || "生成二维码失败");
    pairing.value = data.data;
    pairingDeviceIds = new Set(status.value.devices.map(device => device.id));
  } catch (cause) {
    if (!request.signal.aborted) error.value = errorMessage(cause);
  } finally {
    if (pairingController === request) generating.value = false;
  }
}

async function revokeDevice(id: string) {
  if (busy.value) return;
  revoking.value = true;
  error.value = "";
  try {
    await confirmDialog.confirm("撤销后，这个设备将无法继续访问当前 Coda Bot。", "撤销设备授权", { confirmButtonText: "撤销授权", cancelButtonText: "取消", type: "warning" });
    const { data } = await axios.post<ApiResponse<unknown>>("/api/mobileLink/revoke", { id }, { headers });
    if (data.code !== 200) throw new Error(data.message || "撤销授权失败");
    await loadStatus(false);
  } catch (cause) {
    if (cause !== "cancel" && cause !== "close") error.value = errorMessage(cause);
  } finally {
    revoking.value = false;
  }
}

watch(pairingUrl, () => {
  pairing.value = undefined;
  pairingMessage.value = "";
  pairedSuccessfully.value = pairingFinished.value = false;
  autoPairingUrl = "";
});
watch(() => props.visible, visible => {
  clearInterval(timer);
  readController?.abort();
  pairingController?.abort();
  pairingController = undefined;
  generating.value = false;
  loading.value = polling = false;
  pairing.value = undefined;
  pairingMessage.value = "";
  pairedSuccessfully.value = pairingFinished.value = false;
  autoPairingUrl = "";
  if (!visible || isRemoteConnection) return;
  addressMode.value = "lan";
  selectedAddress.value = "";
  void loadStartup();
  void loadStatus();
  updatePolling();
}, { immediate: true });
watch([() => props.visible, () => status.value?.enabled, pairingUrl, pairing, busy], () => {
  if (props.visible && status.value?.enabled && pairingUrl.value && !pairing.value && !pairingFinished.value && !busy.value && autoPairingUrl !== pairingUrl.value) {
    void generatePairing();
  }
});

function updatePolling() {
  clearInterval(timer);
  if (props.visible && !isRemoteConnection && !document.hidden) timer = setInterval(() => { void loadStatus(false, true); }, 3000);
}

function visibilityChanged() {
  updatePolling();
  if (!document.hidden) void loadStatus(false, true);
}

onMounted(() => document.addEventListener("visibilitychange", visibilityChanged));
onBeforeUnmount(() => {
  readController?.abort();
  pairingController?.abort();
  clearInterval(timer);
  document.removeEventListener("visibilitychange", visibilityChanged);
});
</script>

<style lang="scss" scoped>
.deviceLink {
  position: relative;
  display: flex;
  flex-direction: column;
  min-width: 0;

  .compactIconButton {
    gap: var(--uiSpace4);
  }

  .codeText {
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    overflow-wrap: anywhere;
    user-select: text;
  }

  .warningText {
    color: var(--uiWarningText);
  }

  .modeList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    margin: var(--uiSpace4) 0 0;
    padding-left: var(--uiSpace16);
  }

  .pairingBody {
    display: flex;
    flex-basis: 100%;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace16) var(--uiSpace24);
    min-width: 0;
    padding-top: var(--uiSpace4);

    .pairingCode {
      display: flex;
      flex-shrink: 0;
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgFixedWhite);
      box-shadow: none;

      :deep(svg) {
        display: block;
        width: 100%;
        height: auto;
      }
    }

    .manualList {
      display: flex;
      flex: 1 1 200px;
      flex-direction: column;
      gap: var(--uiSpace12);
      min-width: 0;

      .manualItem {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace12);
        min-width: 0;

        .manualCode {
          color: var(--uiTextPrimary);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontTitle);
          font-weight: 600;
          line-height: var(--uiLineTitle);
          font-variant-numeric: tabular-nums;
          overflow-wrap: anywhere;
          user-select: text;
        }
      }
    }
  }

  .chevronIcon {
    color: var(--uiTextTertiary);
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &.expanded {
      transform: rotate(90deg);
    }
  }

  .addressSelect {
    width: min(220px, 100%);
  }

  .urlInput {
    width: min(260px, 100%);
  }

  .directoryList {
    display: flex;
    flex-basis: 100%;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    min-width: 0;

    .directoryChip {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      max-width: 100%;
      padding: var(--uiSpace4) var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      .directoryPath {
        min-width: 0;
        overflow-wrap: anywhere;
      }

      .directoryRemove {
        display: inline-flex;
        flex-shrink: 0;
        align-items: center;
        justify-content: center;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;

        &:hover {
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: 0;
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }
      }
    }
  }
}
</style>
