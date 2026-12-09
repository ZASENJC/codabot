<template>
  <section class="permissionConnectorPanel" :aria-busy="loading">
    <inlineAlert v-if="state && !state.enabled" type="info" showIcon title="权限连接器已停用：长期授权、群聊主人身份与待批请求都暂不生效，数据保留，重新启用后恢复。" />
    <inlineAlert v-if="error" :title="error" type="error" showIcon />

    <div class="panelSection">
      <div class="sectionHead">
        <span class="sectionTitle">待批请求</span>
        <span class="sectionMeta">{{ pendingItems.length ? `${pendingItems.length} 条等待批准` : "没有等待批准的请求" }}</span>
      </div>
      <p class="sectionHint">QQ 等 IM 与例行任务里没有人当场批准，需要授权的操作会先停下，到这里或 Coda 会话里的授权卡上批准后自动继续。</p>
      <div v-for="item in pendingItems" :key="item.id" class="pendingBlock">
        <pendingItem :item="item" :busy="resolving[item.id]" :disabled="disabled || !state?.enabled" @resolve="resolve(item, $event)" />
      </div>
      <disclosureSection v-if="resolvedItems.length" :title="`最近处理（${resolvedItems.length}）`" borderless>
        <div class="resolvedList">
          <pendingItem v-for="item in resolvedItems" :key="item.id" :item="item" />
        </div>
      </disclosureSection>
    </div>

    <div class="panelSection">
      <div class="sectionHead">
        <span class="sectionTitle">群聊里认出主人</span>
      </div>
      <p class="sectionHint">私聊按各 IM 插件里绑定的主人账号识别；群聊里的成员身份与私聊不同，需要在群里认领一次。</p>
      <div v-for="connector in state?.connectors ?? []" :key="connector.id" class="ownerBlock">
        <div class="ownerRow">
          <span class="ownerText">
            {{ connector.name }}：{{ state?.unionOwners.includes(connector.id) ? "已记下主人的统一身份，平台提供统一身份的群会自动认出" : "认领过的群里认出主人" }}
          </span>
          <actionButton
            v-if="!claimFor(connector.id)"
            size="small"
            variant="secondary"
            :disabled="disabled || !state?.enabled || !!claimCode"
            @click="startClaim(connector.id)">
            在群里认出我
          </actionButton>
        </div>
        <div v-if="claimFor(connector.id) && candidate" class="claimBox" role="status" aria-live="polite">
          <span class="claimHint">
            {{ formatTime(candidate.at) }}，群 <span dir="ltr" :title="candidate.groupId">{{ shortId(candidate.groupId) }}</span> 里的「{{ candidate.senderName || "QQ 用户" }}」发来了认领码。是你本人吗？确认后才会在这个群里按主人对待。如果你没在群里发过这个码，请选「不是我」。还剩 {{ claimLeft }}。
          </span>
          <actionButton size="small" :disabled="disabled" @click="confirmClaim(true)">是我</actionButton>
          <actionButton size="small" variant="secondary" :disabled="disabled" @click="confirmClaim(false)">不是我</actionButton>
        </div>
        <div v-else-if="claimFor(connector.id) && state?.claim?.voided" class="claimBox" role="status" aria-live="polite">
          <span class="claimHint">群里发来的错码太多，这次认领已作废。需要的话请重新开始。</span>
          <actionButton size="small" variant="secondary" :disabled="disabled" @click="cancelClaim">知道了</actionButton>
        </div>
        <div v-else-if="claimFor(connector.id) && claimCode" class="claimBox" role="status" aria-live="polite">
          <span class="claimCode" dir="ltr">{{ claimCode }}</span>
          <span class="claimHint">
            {{ claimLeft }} 内，在要认出你的群里 @ 机器人发送这 6 位数字。群里累计发错 5 次就作废；有人发对后还要你在这里确认。
            <template v-if="state?.claim?.ownerMissing">收到过正确的认领码，但这个平台还没绑定主人，绑定后请重新发送。</template>
            <template v-if="state?.claim?.wrongAttempts">群里已有 {{ state.claim.wrongAttempts }} 次错码。</template>
          </span>
          <actionButton size="small" variant="secondary" :disabled="disabled" @click="cancelClaim">取消</actionButton>
        </div>
        <div v-else-if="claimFor(connector.id)" class="claimBox" role="status" aria-live="polite">
          <span class="claimHint">
            认领进行中，还剩 {{ claimLeft }}（认领码只在开始时显示）。
            <template v-if="state?.claim?.ownerMissing">收到过正确的认领码，但这个平台还没绑定主人，绑定后请重新发送。</template>
            <template v-if="state?.claim?.wrongAttempts">群里已有 {{ state.claim.wrongAttempts }} 次错码。</template>
          </span>
          <actionButton size="small" variant="secondary" :disabled="disabled" @click="cancelClaim">取消</actionButton>
        </div>
        <div v-if="groupsOf(connector.id).length" class="chipList" role="list" :aria-label="`${connector.name} 已认领的群`">
          <span v-for="group in groupsOf(connector.id)" :key="group.groupId" class="chip" role="listitem">
            <span class="chipText" dir="ltr" :title="group.groupId">群 {{ shortId(group.groupId) }}</span>
            <span class="chipMeta">{{ formatTime(group.claimedAt) }}</span>
            <button type="button" class="chipRemove" :disabled="disabled" :aria-label="`不再在群 ${shortId(group.groupId)} 里认出我`" @click="removeOwner(group)">
              <icon-x :size="12" aria-hidden="true" />
            </button>
          </span>
        </div>
      </div>
    </div>

    <div class="panelSection">
      <div class="sectionHead">
        <span class="sectionTitle">工具授权</span>
        <span class="sectionMeta">{{ toolGrants.length ? `${toolGrants.length} 项` : "暂无" }}</span>
      </div>
      <p class="sectionHint">主人在 IM 里让 Coda 做事时，这些工具不再停下等批准。只对主人的消息生效，别人的消息照旧受限。</p>
      <div v-for="grant in toolGrants" :key="grant.id" class="grantRow">
        <span class="grantText">
          <span class="grantTitle">{{ grant.scopeTitle }} · {{ grant.label || grant.tool }}</span>
          <span class="grantMeta">{{ grantMeta(grant) }}</span>
        </span>
        <button type="button" class="iconButton" :disabled="disabled || revoking === grant.id" :aria-label="`撤销 ${grant.label || grant.tool}`" @click="revoke(grant)">
          <icon-x :size="14" aria-hidden="true" />
        </button>
      </div>
    </div>

    <div class="panelSection">
      <div class="sectionHead">
        <span class="sectionTitle">任务卡授权</span>
        <span class="sectionMeta">{{ taskGrants.length ? `${taskGrants.length} 项` : "暂无" }}</span>
      </div>
      <p class="sectionHint">例行任务、记忆卡这些固定任务里放开的操作。只有同一个工具、且不超出批准时那几类操作才放行；删掉例行任务会一并删掉它的授权。</p>
      <div v-for="group in taskGroups" :key="group.key" class="taskGroup">
        <span class="taskGroupTitle">{{ group.kind === "routine" ? "例行任务" : "记忆卡" }}「{{ group.title || "未命名" }}」</span>
        <div v-for="grant in group.grants" :key="grant.id" class="grantRow">
          <span class="grantText">
            <span class="grantTitle">{{ grant.label || grant.tool }}：{{ grant.codes.map(riskCodeLabel).join("、") }}</span>
            <span class="grantMeta">{{ grantMeta(grant) }}</span>
          </span>
          <button type="button" class="iconButton" :disabled="disabled || revoking === grant.id" :aria-label="`撤销 ${grant.label || grant.tool}`" @click="revoke(grant)">
            <icon-x :size="14" aria-hidden="true" />
          </button>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import disclosureSection from "@/components/ui/disclosureSection.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import pendingItem from "./pendingItem.vue";
import { formatTime, riskCodeLabel, type CallAction, type ConnectorState, type GrantView, type OwnerGroupView, type PendingView, type ResolveChoice } from "./grantTypes";

const props = defineProps<{ disabled: boolean; modelValue: Record<string, unknown>; callAction: CallAction }>();
const state = ref<ConnectorState>();
const error = ref("");
const loading = ref(false);
const resolving = ref<Record<string, string>>({});
const revoking = ref("");
const claimCode = ref("");
const claimExpiresAt = ref(0);
const now = ref(Date.now());
let refreshTimer: ReturnType<typeof setInterval> | undefined;
let clockTimer: ReturnType<typeof setInterval> | undefined;
let closed = false;

const pendingItems = computed(() => state.value?.pending.filter(item => item.status === "pending") ?? []);
const resolvedItems = computed(() => state.value?.pending.filter(item => item.status !== "pending") ?? []);
const toolGrants = computed(() => state.value?.grants.filter(grant => grant.scopeKind === "connector") ?? []);
const taskGrants = computed(() => state.value?.grants.filter(grant => grant.scopeKind !== "connector") ?? []);
const taskGroups = computed(() => {
  const groups = new Map<string, { key: string; kind: string; title: string; grants: GrantView[] }>();
  for (const grant of taskGrants.value) {
    const key = JSON.stringify(grant.scope);
    const group = groups.get(key) ?? { key, kind: grant.scopeKind, title: grant.scopeTitle, grants: [] };
    group.grants.push(grant);
    groups.set(key, group);
  }
  return [...groups.values()];
});
const claimLeft = computed(() => {
  const seconds = Math.max(0, Math.round((claimExpiresAt.value - now.value) / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
});

function groupsOf(connector: string): OwnerGroupView[] {
  return state.value?.owners.filter(owner => owner.connector === connector) ?? [];
}
function claimFor(connector: string) {
  return state.value?.claim?.connector === connector;
}
const candidate = computed(() => state.value?.claim?.candidate ?? null);
function shortId(id: string) {
  return id.length > 10 ? `${id.slice(0, 8)}…` : id;
}
function grantMeta(grant: GrantView) {
  const used = grant.useCount ? `用过 ${grant.useCount} 次 · 最近 ${formatTime(grant.lastUsedAt)}` : "还没用过";
  const via = grant.createdVia === "conversation" ? "对话里授予" : "批准请求时授予";
  return `${via} · ${formatTime(grant.createdAt)} · ${used}`;
}
function message(cause: unknown, fallback: string) {
  return cause instanceof Error && cause.message ? cause.message : fallback;
}

async function refresh() {
  if (closed) return;
  try {
    const next = await props.callAction("state") as ConnectorState;
    if (closed) return;
    const hadClaim = Boolean(state.value?.claim);
    state.value = next;
    if (!next.claim) {
      if (hadClaim && claimCode.value) error.value = "";
      claimCode.value = "";
    } else {
      // 群里有人发对码后，服务端会把有效期延到足够确认的时间。
      claimExpiresAt.value = next.claim.expiresAt;
    }
  } catch (cause) {
    error.value = message(cause, "读取权限连接器失败");
  }
}

async function run(task: () => Promise<unknown>, fallback: string) {
  error.value = "";
  try {
    await task();
  } catch (cause) {
    error.value = message(cause, fallback);
  }
  await refresh();
}

async function resolve(item: PendingView, choice: ResolveChoice) {
  if (resolving.value[item.id]) return;
  resolving.value = { ...resolving.value, [item.id]: `${choice.decision}:${choice.scope ?? ""}` };
  await run(() => props.callAction("resolve", { id: item.id, decision: choice.decision, ...(choice.scope ? { scope: choice.scope } : {}) }), "处理请求失败");
  const { [item.id]: _, ...rest } = resolving.value;
  resolving.value = rest;
}

async function revoke(grant: GrantView) {
  revoking.value = grant.id;
  await run(() => props.callAction("revoke", { id: grant.id }), "撤销授权失败");
  revoking.value = "";
}

async function startClaim(connector: string) {
  await run(async () => {
    const result = await props.callAction("startClaim", { connector }) as { code: string; expiresAt: number };
    claimCode.value = result.code;
    claimExpiresAt.value = result.expiresAt;
  }, "生成认领码失败");
}

async function cancelClaim() {
  claimCode.value = "";
  await run(() => props.callAction("cancelClaim"), "取消认领失败");
}

async function confirmClaim(accept: boolean) {
  claimCode.value = "";
  await run(() => props.callAction("confirmClaim", { accept }), "确认认领失败");
}

async function removeOwner(group: OwnerGroupView) {
  await run(() => props.callAction("removeOwner", { connector: group.connector, groupId: group.groupId }), "移除失败");
}

onMounted(async () => {
  loading.value = true;
  await refresh();
  loading.value = false;
  // 待批与认领状态由后台更新：面板打开期间每 5 秒刷新一次，认领倒计时每秒走。
  refreshTimer = setInterval(() => void refresh(), 5000);
  clockTimer = setInterval(() => { now.value = Date.now(); }, 1000);
});
onBeforeUnmount(() => {
  closed = true;
  clearInterval(refreshTimer);
  clearInterval(clockTimer);
});
</script>

<style scoped lang="scss">
.permissionConnectorPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace20);
  min-width: 0;

  .panelSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;
  }

  .sectionHead {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--uiSpace8);
  }

  .sectionTitle {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
  }

  .sectionMeta,
  .sectionHint,
  .grantMeta,
  .chipMeta,
  .claimHint {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .pendingBlock {
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
  }

  .resolvedList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .ownerBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
  }

  .ownerRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
  }

  .ownerText {
    flex: 1 1 200px;
    min-width: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .claimBox {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8) var(--uiSpace12);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
  }

  .claimCode {
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontTitleSm, 18px);
    font-weight: 600;
    letter-spacing: 0.2em;
  }

  .claimHint {
    flex: 1 1 200px;
    min-width: 0;
  }

  .chipList {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace2) var(--uiSpace4) var(--uiSpace2) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
  }

  .chipText {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .chipRemove,
  .iconButton {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: var(--uiSpace4);
    border: none;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextTertiary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    &:disabled { cursor: default; opacity: 0.5; }
  }

  .taskGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
  }

  .taskGroupTitle {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    line-height: var(--uiLineLabel);
  }

  .grantRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-width: 0;
  }

  .grantText {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;
  }

  .grantTitle {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    overflow-wrap: anywhere;
  }
}
</style>
