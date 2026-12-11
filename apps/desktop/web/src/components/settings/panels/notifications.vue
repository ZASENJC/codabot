<template>
  <div class="notificationsPanel">
    <div class="settingSubTitle">桌面通知</div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="doneNoticeTitle" class="settingRowTitle">任务完成通知</span>
        <span class="settingRowDesc">设置 Coda 完成回复后何时弹出系统通知。</span>
      </div>
      <div class="settingRowControl">
        <selectBox
          class="noticeSelect"
          :modelValue="notificationSettings.doneMode"
          :disabled="!supported"
          aria-labelledby="doneNoticeTitle"
          @change="value => onChangeDoneMode(value as NotificationDeliveryMode)">
          <selectOption
            v-for="item in notificationDeliveryOptions"
            :key="item.value"
            :label="item.label"
            :value="item.value" />
        </selectBox>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="approvalNoticeTitle" class="settingRowTitle">请求授权通知</span>
        <span class="settingRowDesc">需要你批准工具调用或敏感操作时显示提醒。</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="notificationSettings.approvalEnabled"
          :disabled="!supported"
          aria-labelledby="approvalNoticeTitle"
          @change="value => onToggleSystemNotice('approvalEnabled', value === true)" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="askNoticeTitle" class="settingRowTitle">向你提问通知</span>
        <span class="settingRowDesc">对话中等待你回答问题时显示提醒。</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="notificationSettings.askEnabled"
          :disabled="!supported"
          aria-labelledby="askNoticeTitle"
          @change="value => onToggleSystemNotice('askEnabled', value === true)" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="soundStyleTitle" class="settingRowTitle">通知提示音</span>
        <span class="settingRowDesc">任务完成、请求授权和向你提问时的提示音。</span>
      </div>
      <div class="settingRowControl soundControl">
        <tooltipHint
          v-if="notificationSettings.soundStyle !== 'off'"
          content="试听当前提示音"
          placement="top">
          <actionButton
            variant="ghost"
            size="small"
            iconOnly
            aria-label="试听当前提示音"
            @click="previewCurrent">
            <icon-volume :size="16" aria-hidden="true" />
          </actionButton>
        </tooltipHint>
        <selectBox
          class="noticeSelect"
          :modelValue="notificationSettings.soundStyle"
          aria-labelledby="soundStyleTitle"
          @change="value => onChangeSoundStyle(value as NotificationSoundStyle)">
          <selectOption
            v-for="item in notificationSoundOptions"
            :key="item.value"
            :label="item.label"
            :value="item.value" />
        </selectBox>
      </div>
    </div>

    <inlineAlert
      v-if="!supported"
      class="permissionHint"
      type="info">
      当前运行环境不支持系统桌面通知，仅合成提示音可用。
    </inlineAlert>
    <inlineAlert
      v-else-if="anySystemEnabled && permission === 'denied'"
      class="permissionHint"
      type="warning">
      系统通知权限已被拒绝，请在系统设置中允许 Coda 发送通知。
    </inlineAlert>
    <inlineAlert
      v-else-if="notificationSettings.soundStyle === 'system' && !anySystemEnabled"
      class="permissionHint"
      type="info">
      系统默认提示音跟随系统通知播放，开启上方任一系统通知后生效。
    </inlineAlert>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { IconVolume } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import {
  notificationDeliveryOptions,
  notificationSoundOptions,
  previewNotificationSound,
  requestSystemNotificationPermission,
  systemNotificationPermission,
  systemNotificationSupported,
} from "@/lib/notifications";
import {
  notificationSettings,
  updateNotificationSettings,
  type NotificationDeliveryMode,
  type NotificationSoundStyle,
} from "@/stores/settings";

const supported = systemNotificationSupported();
const permission = ref<NotificationPermission | "unsupported">(systemNotificationPermission());
const anySystemEnabled = computed(() =>
  notificationSettings.value.doneMode !== "off"
  || notificationSettings.value.approvalEnabled
  || notificationSettings.value.askEnabled,
);

function refreshPermission() {
  permission.value = systemNotificationPermission();
}

async function ensurePermission() {
  if (!supported) return;
  permission.value = await requestSystemNotificationPermission();
}

async function onChangeDoneMode(mode: NotificationDeliveryMode) {
  updateNotificationSettings({ doneMode: mode });
  if (mode !== "off") await ensurePermission();
}

async function onToggleSystemNotice(field: "approvalEnabled" | "askEnabled", enabled: boolean) {
  updateNotificationSettings({ [field]: enabled });
  if (enabled) await ensurePermission();
}

function onChangeSoundStyle(style: NotificationSoundStyle) {
  updateNotificationSettings({ soundStyle: style });
  if (style !== "off" && style !== "system") {
    void previewNotificationSound(style);
  }
}

async function previewCurrent() {
  const result = await previewNotificationSound(notificationSettings.value.soundStyle);
  refreshPermission();
  if (result === "denied") {
    toast.warning("系统通知权限未开启，无法试听系统默认提示音");
  } else if (result === "unsupported") {
    toast.info("当前环境不支持系统通知");
  }
}

onMounted(() => {
  refreshPermission();
});
</script>

<style scoped lang="scss">
.notificationsPanel {
  display: flex;
  flex-direction: column;

  .soundControl {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .noticeSelect {
    width: 148px;
  }

  .permissionHint {
    margin-top: var(--uiSpace12);
  }
}
</style>
