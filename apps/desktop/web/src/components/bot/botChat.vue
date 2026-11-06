<template>
  <section class="botChat" :aria-label="`与 ${bot.name} 对话`">
    <div class="chatBody" @click="openMember" @contextmenu="openMemberMenu">
      <conversation
        v-if="session"
        ref="view"
        :active="active"
        :initialSession="session"
        :sessionFile="bot.file"
        :disabled="false"
        :placeholder="`给 ${bot.name} 发消息`"
        :intro="intro"
        @settled="sync"
        @retryIntro="generateIntro" />
      <div v-else-if="error" class="chatNotice" role="alert">
        <p>{{ error }}</p>
        <el-button @click="load">重试</el-button>
      </div>
      <div v-else class="chatNotice" aria-busy="true" aria-label="正在打开" />
    </div>
    <botTimers v-model="timersVisible" :bot="bot" :modelId="modelId" />
    <el-dropdown v-if="bot.members" ref="memberMenu" trigger="contextmenu" virtualTriggering :virtualRef="memberAnchor" placement="bottom-start" :showArrow="false" @command="runMemberCommand">
      <template #dropdown>
        <el-dropdown-menu v-if="menuMember" :aria-label="menuMember.name">
          <el-dropdown-item command="mention" :icon="IconAt">@{{ menuMember.name }}</el-dropdown-item>
          <el-dropdown-item command="detail" :icon="IconInfoCircle">详情</el-dropdown-item>
        </el-dropdown-menu>
      </template>
    </el-dropdown>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { ElMessage, ElMessageBox, type ElDropdown } from "element-plus";
import { IconAt, IconInfoCircle } from "@tabler/icons-vue";
import { parseBotIntro } from "@coda/bot";
import { locale } from "@coda/i18n/vue";
import { readAgentEvents } from "@/components/agent/replyStream";
import { modelChoices } from "@/stores/settings";
import { isMobile } from "@/lib/platform";
import conversation from "@/components/agent/conversation.vue";
import { useAgentScope } from "@/components/agent/scope";
import type { AgentConversation, AgentIntro } from "@/components/agent/types";
import botTimers from "./botTimers.vue";
import { botLastModel, botRequest, errorMessage, findBot, loadBots, type BotIntro, type BotSummary } from "./botState";

// 对话区只有消息与输入框；例行任务和删除由卡牌菜单调用 command()，重命名在卡牌上就地进行。
const { bot, active } = defineProps<{ bot: BotSummary; active: boolean }>();
const emit = defineEmits<{ removed: []; open: [file: string]; detail: [file: string] }>();
const memberMenu = ref<InstanceType<typeof ElDropdown>>();
const memberAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const menuMember = shallowRef<BotSummary>();
const scope = useAgentScope();
const session = ref<AgentConversation>();
const error = ref("");
const view = ref<InstanceType<typeof conversation>>();
const timersVisible = ref(false);
const introState = ref<AgentIntro>({});
// 本页正在生成或刚生成的开场（含改名后重新生成）优先，其次是已保存的。
const intro = computed<AgentIntro | undefined>(() => {
  const value = introState.value.greeting || introState.value.loading || introState.value.error ? introState.value : bot.intro;
  return isMobile && bot.isDefault && value ? { ...value, suggestions: [] } : value;
});
// ACT: 启动推荐与页面新建的例行任务用会话最近一次选的模型（每轮结束后随会话刷新），新会话沿用主人上次选的，都没有时取第一个可用模型；以后可改为跟随输入框的选择。
const modelId = computed(() => session.value?.modelId
  || modelChoices.value.find(item => item.modelId === botLastModel.value?.modelId)?.modelId
  || modelChoices.value[0]?.modelId);
let seenModified = bot.modified;
let refreshing = false;

function readSession() {
  return botRequest<AgentConversation>("get", "/api/agent/get", { directory: scope.directory(), sessionFile: bot.file });
}

async function load() {
  error.value = "";
  try {
    seenModified = bot.modified;
    session.value = await readSession();
  } catch (err) {
    error.value = errorMessage(err, "读取对话失败");
  }
}
void load();

type IntroEvent = { type: "text"; delta: string; message?: string } | ({ type: "intro"; message?: string } & BotIntro);
let introController: AbortController | undefined;

// 开场白流式返回：边收边按行解析，招呼和推荐写到哪显示到哪；收到校验后的结果才算完成，推荐按钮在此之前不可点。
async function generateIntro() {
  const model = modelId.value;
  if (!model || introState.value.loading) return;
  introState.value = { loading: true };
  const controller = new AbortController();
  introController = controller;
  try {
    const response = await fetch("/api/bot/intro", {
      method: "POST",
      headers: { "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1" },
      body: JSON.stringify({ file: bot.file, modelId: model }),
      signal: controller.signal,
    });
    let text = "";
    for await (const event of readAgentEvents<IntroEvent>(response, controller.signal)) {
      if (event.type === "text") {
        text += event.delta;
        introState.value = { loading: true, ...parseBotIntro(text) };
      } else introState.value = { greeting: event.greeting, suggestions: event.suggestions };
    }
    if (introState.value.loading) throw new Error("没有收到开场推荐，请重试");
    await loadBots();
  } catch (err) {
    if (!controller.signal.aborted) introState.value = { error: errorMessage(err, "没能准备开场推荐") };
  }
}
onBeforeUnmount(() => introController?.abort());

// 还没聊过、也没有开场推荐时，按名称生成一次；模型列表晚到时等它就绪。
watch(() => [session.value, modelId.value] as const, ([current, model]) => {
  if (current && !current.messages.length && model && !bot.intro && !introState.value.loading && !introState.value.error && !introState.value.greeting) void generateIntro();
}, { immediate: true });

// 换上服务端的最新会话：成功换上后才记为已看到读取前的版本，会话的模型等信息一并更新。
async function sync() {
  if (!session.value || refreshing || view.value?.isBusy()) return;
  const modified = bot.modified;
  refreshing = true;
  try {
    const latest = await readSession();
    session.value = latest;
    if (view.value?.refresh(latest)) seenModified = modified;
  } catch {
    // ACT: 后台读取失败不打扰用户，下一轮继续；打开失败才提示。
  } finally {
    refreshing = false;
  }
}

// 其他 bot 转达、群聊交接和例行任务在后台写入会话：列表轮询发现变化或正在后台回复时读取最新内容；本页一轮对话结束后也读取一次。
watch(() => [bot.modified, bot.running] as const, ([modified, running]) => {
  if (modified !== seenModified || running) void sync();
});

// 还没聊过时改了名（卡牌上或其他客户端），开场推荐跟着新名称重新准备；默认 Coda 的开场推荐是固定的，不重新生成。
watch(() => bot.name, () => {
  if (!bot.isDefault && session.value && !session.value.messages.length && !bot.preview) void generateIntro();
});

async function remove() {
  try {
    await ElMessageBox.confirm(`删除后「${bot.name}」的对话记录和例行任务都会删除，无法恢复。`, bot.members ? "删除群聊" : "删除 Coda", {
      type: "warning", confirmButtonText: "删除", cancelButtonText: "取消",
    });
  } catch { return; }
  try {
    await botRequest("delete", "/api/bot/remove", { file: bot.file });
    emit("removed");
    await loadBots();
  } catch (err) {
    ElMessage.error(errorMessage(err, "删除失败"));
  }
}

// 群聊里成员消息的头像：左键进入和它的单聊，右键弹出菜单：@它让下一条消息只交给它，或查看它的详情。其他位置的右键保持系统菜单。
function clickedMember(event: MouseEvent) {
  if (!bot.members || !(event.target instanceof Element)) return undefined;
  const file = event.target.closest<HTMLElement>("[data-member-file]")?.dataset.memberFile;
  return file ? findBot(file) : undefined;
}

function openMember(event: MouseEvent) {
  const member = clickedMember(event);
  if (member) emit("open", member.file);
}

async function openMemberMenu(event: MouseEvent) {
  const member = clickedMember(event);
  if (!member) return;
  event.preventDefault();
  memberMenu.value?.handleClose();
  menuMember.value = member;
  // 键盘触发（坐标为 0）时对齐头像。
  const anchor = event.clientX || event.clientY ? new DOMRect(event.clientX, event.clientY, 0, 0) : (event.target as Element).getBoundingClientRect();
  memberAnchor.value = { getBoundingClientRect: () => anchor };
  await nextTick();
  memberMenu.value?.handleOpen();
}

function runMemberCommand(command: string) {
  const member = menuMember.value;
  if (!member) return;
  if (command === "mention") view.value?.talkTo({ file: member.file, name: member.name });
  else if (command === "detail") emit("detail", member.file);
}

function command(name: "timers" | "remove") {
  if (name === "timers") timersVisible.value = true;
  else void remove();
}
defineExpose({ command });
</script>

<style scoped lang="scss">
.botChat {
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  min-height: 0;
  // 顶部没有标题，只避开 macOS 的窗口拖动带。
  padding-top: var(--windowInsetTop);

  .chatBody {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-self: center;
    width: min(100%, 820px);
    min-height: 0;
    font-size: var(--uiFontBody);

    // 会话右侧不显示滚动条（仍可滚轮、触控和键盘滚动），也不预留滚动条的位置。
    :deep(.messageList) {
      scrollbar-width: none;
      scrollbar-gutter: auto;

      &::-webkit-scrollbar { display: none; }
    }

    // bot 的回复正文是气泡；工具状态行、任务卡和群成员消息保持各自样式。
    :deep(.chatEntry.assistant > .chatDetail > .messageContent > .messageMarkdown) {
      align-self: flex-start;
      box-sizing: border-box;
      max-width: 85%;
      padding: 10px 14px;
      border-radius: var(--uiRadiusLg);
      background: var(--uiFillSubtle);
    }

    :deep(.messageContent .messageMarkdown),
    :deep(.messageContent .messageText) {
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
    }
  }

  .chatNotice {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace12);
    color: var(--uiTextSecondary);

    p { margin: 0; }
  }
}

</style>
