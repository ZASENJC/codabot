<template>
  <modalDialog
    :modelValue="Boolean(state)"
    :title="usable ? '启用持久会话' : '未检测到可用的 tmux'"
    width="520px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) emit('close'); }">
    <div v-if="state" class="persistBody">
      <template v-if="usable">
        <p class="lead">
          将在服务器上以独立的受管 tmux 服务运行终端（<code>tmux -L coda-harness -f /dev/null</code>）：断网、合盖或关闭本应用后，远端程序继续运行，下次可直接接回。
          不会读取或修改你的 <code>~/.tmux.conf</code>，也不影响你自己的 tmux 会话。
        </p>
        <p class="subTitle">随启动命令应用的选项</p>
        <ul class="optionList">
          <li v-for="item in managedOptions" :key="item">{{ item }}</li>
        </ul>
        <div v-if="state.probe.killsUserProcesses" class="warnBox" role="alert">
          <p>这台服务器会在 SSH 退出后结束你的用户进程，tmux 也无法在断开后保活。可执行下面的命令开启 linger（在可见终端中运行，不会静默执行）：</p>
          <template v-if="state.probe.lingerCommand">
            <textarea v-model="lingerText" class="commandArea" spellcheck="false" aria-label="linger 命令" />
            <actionButton variant="secondary" size="small" @click="confirmCommand(lingerText)">
              {{ commandConfirm === "linger" ? "确认：在终端中执行" : "在终端中执行此命令" }}
            </actionButton>
          </template>
        </div>
        <label class="rememberRow"><input v-model="remember" type="checkbox" />记住此主机的选择</label>
      </template>
      <template v-else>
        <p class="lead">
          {{ state.probe.tmux.installed ? `服务器上的 tmux ${state.probe.tmux.version ?? ""} 版本过低，无法使用受管选项。` : "服务器上没有安装 tmux。" }}
          没有 tmux 时，断网或关闭 Harness 会中断远端运行的 CLI Agent。
        </p>
        <div v-if="showInstall" class="installBox">
          <template v-if="state.probe.installCommand">
            <p class="subTitle">安装命令（可编辑）将在可见的终端内执行，需要时可在终端中输入 sudo 密码：</p>
            <textarea v-model="installText" class="commandArea" spellcheck="false" aria-label="安装命令" />
            <actionButton variant="ink" size="small" @click="emit('run', installText)">确认并在终端中执行</actionButton>
          </template>
          <p v-else class="subTitle">无法识别服务器的发行版，请手动安装 tmux 后重新新建终端。</p>
        </div>
      </template>
    </div>
    <template #footer>
      <template v-if="usable">
        <actionButton variant="ghost" size="small" @click="emit('choose', 'plain', remember)">本次使用普通终端</actionButton>
        <actionButton variant="ink" size="small" @click="emit('choose', 'tmux', remember)">启用持久会话（推荐）</actionButton>
      </template>
      <template v-else>
        <actionButton variant="ghost" size="small" class="neverAsk" @click="emit('neverAsk')">不再提示此主机</actionButton>
        <actionButton variant="secondary" size="small" @click="showInstall = !showInstall">查看安装命令并安装 tmux</actionButton>
        <actionButton variant="ink" size="small" @click="emit('choose', 'plain', false)">使用普通终端直接连接（不修改服务器）</actionButton>
      </template>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useHost } from "../host";
import type { PersistenceDialogState } from "./terminalOpener";

const { components: { modalDialog, actionButton } } = useHost();

const props = defineProps<{ state: PersistenceDialogState | null }>();
const emit = defineEmits<{
  close: [];
  choose: [persistence: "plain" | "tmux", remember: boolean];
  neverAsk: [];
  run: [command: string];
}>();

const remember = ref(false);
const showInstall = ref(false);
const lingerText = ref("");
const installText = ref("");
const commandConfirm = ref("");

const usable = computed(() => Boolean(props.state?.probe.tmux.installed && props.state.probe.tmux.usable));
const managedOptions = computed(() => {
  const terminfo = props.state?.probe.terminfo ?? "tmux-256color";
  return [
    "prefix None 并清空默认键表：tmux 只做持久层，不拦截 TUI 快捷键，多终端由侧边栏标签管理",
    `default-terminal "${terminfo}"，并透传真彩色（RGB）与 bracketed paste`,
    "history-limit 50000、escape-time 10、focus-events on、status off",
    "mouse off、set-clipboard off：保留终端原生选择与复制",
    "window-size latest：多台电脑接入同一会话时以最近活动方尺寸为准",
    "session-closed 钩子：会话结束时清扫该会话在远端的上传目录",
  ];
});

// 每次弹出都重置输入框与确认状态。
watch(() => props.state, state => {
  remember.value = false;
  showInstall.value = false;
  commandConfirm.value = "";
  lingerText.value = state?.probe.lingerCommand ?? "";
  installText.value = state?.probe.installCommand ?? "";
}, { immediate: true });

// 二次确认：第一次点击进入确认态，第二次才发出。
function confirmCommand(command: string) {
  if (commandConfirm.value !== "linger") { commandConfirm.value = "linger"; return; }
  emit("run", command);
}
</script>

<style lang="scss" scoped>
.persistBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  p {
    margin: 0;
  }

  code {
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
  }

  .subTitle {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  .optionList {
    margin: 0;
    padding-left: var(--uiSpace16);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  .warnBox,
  .installBox {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
  }

  .commandArea {
    box-sizing: border-box;
    width: 100%;
    height: 56px;
    padding: var(--uiSpace6) var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    resize: vertical;

    &:focus {
      outline: none;
      background: var(--uiInputFocusBg);
      box-shadow: var(--uiInputFocusShadow);
    }
  }

  .rememberRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }
}

.neverAsk {
  margin-right: auto;
}
</style>
