<template>
  <main>
    <canvasBoard v-if="current" :key="current.serial" ref="editor" :initial="current.board" :boardKey="current.key"
      :account="account" :media="media" :models="models" :loading="loadingModels" :recovered="pendingBoards.has(boardName(current.key))"
      @saved="forgetSnapshot" @login="openLogin()" @notice="warn" />
    <boardHome v-else-if="space && !opening" :space="space" :entries="entries" :mode="mode"
      @open="visit" @create="create" @rename="rename" @remove="remove" />
    <header class="identityBar">
      <div class="brand">
        <button v-if="current" class="homeButton" title="所有画布" aria-label="所有画布" @click="visit()"><icon-layout-grid /></button>
        <img src="/logoMark.svg" alt="" width="32" height="32">
        <button v-if="entry" class="boardName" title="重命名画布" @click="rename(entry)">{{ entry.name }}</button>
        <template v-else><strong>Coda</strong><span>画布</span></template>
      </div>
      <div class="barActions">
        <button v-if="entry" class="localButton" title="在本地 Coda 中打开" aria-label="在本地 Coda 中打开" @click="openLocal">
          <icon-device-desktop-share /><span>在本地 Coda 中打开</span>
        </button>
        <gallerySwitch v-else-if="entries.length && !opening" v-model="mode" label="画布展示方式" />
        <button class="accountButton" :disabled="busy" @click="openLogin()">
          <icon-user-circle :size="19" />
          {{ account?.name || "登录" }}
        </button>
      </div>
    </header>
    <boardDialog ref="prompt" />
    <localHandoff ref="handoff" />
    <dialog ref="loginDialog" aria-label="账号" @click.self="loginDialog?.close()">
      <div class="loginPanel">
        <div class="titleRow">
          <strong>{{ account ? "当前账号" : "登录 Coda" }}</strong>
          <button aria-label="关闭" @click="loginDialog?.close()"><icon-x /></button>
        </div>
        <template v-if="account">
          <span>{{ account.name }}</span>
          <button class="choice" @click="leave" :disabled="busy"><icon-logout />退出登录</button>
        </template>
        <template v-else>
          <label v-if="guestBoards.length"><input type="checkbox" v-model="carry">{{ current ? "登录后复制当前画布到账号" : "登录后复制访客画布到账号" }}</label>
          <button class="choice" @click="login" :disabled="busy"><icon-user-circle />Coda 账号<icon-arrow-up-right /></button>
        </template>
        <span v-if="loginMessage" role="alert">{{ loginMessage }}</span>
      </div>
    </dialog>
    <div v-if="message" class="notice" role="alert">
      {{ message }}<button aria-label="关闭提示" @click="message = ''"><icon-x /></button>
    </div>
  </main>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, watch } from "vue";
import { IconArrowUpRight, IconDeviceDesktopShare, IconLayoutGrid, IconLogout, IconUserCircle, IconX } from "@tabler/icons-vue";
import gallerySwitch from "@coda/canvas/gallerySwitch";
import type { GalleryMode } from "@coda/canvas/galleryTypes";
import { api, ApiError } from "./api";
import { createBoard, listBoards, loadBoard, nextName, openBoard, owner, removeBoard, renameBoard,
  type Board, type BoardEntry, type BoardKey } from "./board";
import type { Account, Model } from "./types";
import { webMediaClient, type WebMediaClient } from "./canvasHost";
import canvasBoard from "./canvasBoard.vue";
import boardHome from "./boardHome.vue";
import boardDialog from "./boardDialog.vue";
import localHandoff from "./localHandoff.vue";

const editor = ref<InstanceType<typeof canvasBoard>>();
const prompt = ref<InstanceType<typeof boardDialog>>();
const handoff = ref<InstanceType<typeof localHandoff>>();
const loginDialog = ref<HTMLDialogElement>();
// 当前身份的画布分区，身份确认前为空。
const space = ref("");
const entries = shallowRef<BoardEntry[]>([]);
const current = shallowRef<{ serial: number; key: BoardKey; board: Board }>();
const entry = computed(() => entries.value.find(item => item.id === current.value?.key[1]));
const opening = ref(false);
const modeKey = "codaCanvasView";
const mode = ref<GalleryMode>(localStorage.getItem(modeKey) === "film" ? "film" : "grid");
watch(mode, value => localStorage.setItem(modeKey, value));
const account = shallowRef<Account | null>(null);
const media = shallowRef<WebMediaClient>();
const models = shallowRef<Model[]>([]);
const busy = ref(false);
const guestBoards = shallowRef<string[]>([]);
const carry = ref(false);
const message = ref("");
const loginMessage = ref("");
const loadingModels = ref(false);
const identityChannel = new BroadcastChannel("codaCanvasAccount");

function warn(reason: unknown) {
  message.value = reason instanceof Error ? reason.message : String(reason);
}

// reason 说明为什么需要登录，此时默认带上正在编辑的画布。
function openLogin(reason = "") {
  if (account.value) guestBoards.value = [];
  else if (current.value) guestBoards.value = editor.value?.hasNodes() ? [current.value.key[1]] : [];
  else guestBoards.value = entries.value.map(item => item.id);
  carry.value = !!reason;
  loginMessage.value = reason;
  loginDialog.value?.showModal();
}

async function identityChange(change: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  loginMessage.value = "";
  try {
    await navigator.locks.request("codaCanvasAccount", change);
  } catch (cause) {
    loginMessage.value = cause instanceof Error ? cause.message : "账号切换失败";
    if (!loginDialog.value?.open) warn(cause);
  } finally {
    busy.value = false;
  }
}

const carryKey = "copyGuest";
function login() {
  return identityChange(async () => {
    await editor.value?.flush();
    await closing;
    const url = await api<string>("cloud/auth/login", null, {});
    if (carry.value) sessionStorage.setItem(carryKey, JSON.stringify(guestBoards.value));
    else sessionStorage.removeItem(carryKey);
    location.assign(url);
  });
}

function leave() {
  return identityChange(async () => {
    try {
      await editor.value?.flush();
    } catch {
      if (!window.confirm("本地修改尚未保存，继续退出可能丢失这些修改。仍要退出吗？")) return;
    }
    try {
      await api("cloud/auth/logout", account.value, {});
    } finally {
      identityChannel.postMessage("changed");
      await updateAccount();
    }
  });
}

// 访客画布保留原样，账号里各存一份副本。
async function copyGuest(ids: string[], next: string) {
  const guest = owner(null);
  const copied: BoardEntry[] = [];
  if (!ids.length || next === guest) return copied;
  for (const source of (await listBoards(guest)).filter(item => ids.includes(item.id)).reverse()) {
    const board = await loadBoard([guest, source.id]);
    if (board) copied.push(await createBoard(next, source.name, board));
  }
  return copied;
}

let revision = 0;
let visits = 0;
const pendingBoards = new Map<string, Board>();
const boardName = (key: BoardKey) => JSON.stringify(key);

function forgetSnapshot(savedKey: BoardKey, savedRevision: number) {
  const pending = pendingBoards.get(boardName(savedKey));
  if (pending && pending.revision < savedRevision) pendingBoards.delete(boardName(savedKey));
}

// 地址记录打开的画布，刷新后回到原处，浏览器后退回到列表。
const boardAddress = (id?: string) => id ? "/#canvas=" + id : "/";
const addressId = () => /^#canvas=([0-9a-f-]{36})$/.exec(location.hash)?.[1];

// 先收起画布再写完未保存的修改。写不进去的留在本页内存，再次打开同一张画布时接着用。
// 返回最近一次收尾，很快又打开同一张画布时也要等它写完，否则会读到旧内容。
let closing = Promise.resolve();
let unsettled = 0;
function closeBoard() {
  const previous = editor.value;
  const key = current.value?.key;
  current.value = undefined;
  handoff.value?.close();
  if (previous && key) {
    const snapshot = previous.snapshot();
    unsettled++;
    closing = previous.flush().catch(cause => {
      pendingBoards.set(boardName(key), snapshot);
      warn(cause);
    }).finally(() => { unsettled--; });
  }
  return closing;
}

function closeSpace() {
  const closed = closeBoard();
  account.value = null;
  media.value = undefined;
  models.value = [];
  entries.value = [];
  space.value = "";
  loginDialog.value?.close();
  return closed;
}

// 按地址显示列表或画布。连续切换时只有最后一次生效。
async function follow() {
  const ticket = ++visits;
  const id = addressId();
  if (current.value && current.value.key[1] === id) return;
  opening.value = !!id;
  try {
    await closeBoard();
    const place = space.value;
    if (ticket !== visits || !place) return;
    const key: BoardKey = [place, id ?? ""];
    const board = id && (pendingBoards.get(boardName(key)) ?? await openBoard(key));
    const saved = await listBoards(place);
    if (ticket !== visits || space.value !== place) return;
    entries.value = saved;
    if (!board) return history.replaceState(null, "", boardAddress());
    if (pendingBoards.has(boardName(key))) warn("上次的修改尚未保存，请保留当前内容");
    current.value = { serial: ticket, key, board };
  } catch (cause) {
    if (ticket === visits) warn(cause);
  } finally {
    if (ticket === visits) opening.value = false;
  }
}

function visit(id?: string) {
  history.pushState(null, "", boardAddress(id));
  void follow();
}

// 列表操作只有几毫秒，不置灰界面，只挡住连点。
let changing = false;
async function change(action: () => Promise<void>) {
  if (changing) return;
  changing = true;
  try { await action(); }
  catch (cause) { warn(cause); }
  finally { changing = false; }
}

function create() {
  return change(async () => {
    const place = space.value;
    const created = await createBoard(place, nextName(entries.value));
    if (space.value === place) visit(created.id);
  });
}

async function rename(target: BoardEntry) {
  const place = space.value;
  const name = await prompt.value?.ask("rename", target.name);
  if (!name || name === target.name || space.value !== place) return;
  await change(async () => {
    await renameBoard([place, target.id], name);
    const saved = await listBoards(place);
    if (space.value === place) entries.value = saved;
  });
}

async function remove(target: BoardEntry) {
  const place = space.value;
  if (!await prompt.value?.ask("remove", target.name) || space.value !== place) return;
  await change(async () => {
    await removeBoard([place, target.id]);
    pendingBoards.delete(boardName([place, target.id]));
    const saved = await listBoards(place);
    if (space.value === place) entries.value = saved;
  });
}

function openLocal() {
  if (!account.value) return openLogin("登录后可以在本地 Coda 中打开");
  const key = current.value?.key;
  if (!key || !entry.value) return;
  void handoff.value?.start({
    account: account.value, name: entry.value.name,
    async load() {
      await editor.value?.flush();
      // 模型目录决定音乐参数怎么换成桌面的写法，还在读就等它。读不到时按已填的内容带过去。
      await modelsLoaded;
      return { board: await loadBoard(key), models: models.value };
    },
  });
}

let modelsLoaded = Promise.resolve();
async function loadModels(client: WebMediaClient, ticket: number) {
  try {
    const own = await client.listModels();
    if (ticket !== revision) return;
    models.value = own;
    // 关联账号的目录要等各站点答复，先让主账号的模型可用。
    const linked = await client.listLinkedModels();
    if (ticket === revision) models.value = [...own, ...linked];
  } catch (cause) {
    if (ticket === revision) warn(cause);
  } finally {
    if (ticket === revision) loadingModels.value = false;
  }
}

// 账号还没确认时先按访客显示，此时没有画布也不急着建。
let guessed = false;
async function showSpace(user: Account | null, ticket: number, guests: string[] = [], waiting = false) {
  const next = owner(user);
  if (ticket !== revision) return;
  if (space.value === next) {
    if (guessed && !entries.value.length) await create();
    guessed = false;
    return;
  }
  guessed = waiting;
  if (space.value) await closeSpace();
  // 复制不成功也照常进入账号，访客画布还在原处。
  const copied = await copyGuest(guests, next).catch((cause): BoardEntry[] => {
    warn(cause);
    return [];
  });
  const saved = await listBoards(next);
  if (ticket !== revision) return;
  // 还没有画布时直接进入一张空白画布。身份尚未确认时先不建。
  let first = copied.length === 1 ? copied[0] : undefined;
  if (!saved.length && !waiting) {
    first = await createBoard(next, nextName([]));
    if (ticket !== revision) return;
  }
  const client = user ? webMediaClient(user) : undefined;
  account.value = user;
  entries.value = saved;
  media.value = client;
  loadingModels.value = !!client;
  if (first) history.replaceState(null, "", boardAddress(first.id));
  space.value = next;
  modelsLoaded = client ? loadModels(client, ticket) : Promise.resolve();
  await follow();
}

async function updateAccount(guests: string[] = []) {
  const ticket = ++revision;
  const closed = account.value ? closeSpace() : Promise.resolve();
  let user: Account | null = null;
  try {
    user = await api<Account | null>("cloud/auth/me");
  } catch (cause) {
    if (ticket === revision) warn(cause instanceof ApiError && cause.status === 401 ? "请重新登录" : "账号暂不可用，当前为访客画布");
  }
  await closed;
  if (ticket !== revision) return;
  await showSpace(user, ++revision, guests).catch(warn);
}

function savedGuests(): string[] {
  try {
    const ids: unknown = JSON.parse(sessionStorage.getItem(carryKey) ?? "[]");
    return Array.isArray(ids) ? ids.filter(id => typeof id === "string") : [];
  } catch { return []; }
}

onMounted(() => {
  const signedIn = location.hash === "#signedIn";
  const guests = signedIn ? savedGuests() : [];
  sessionStorage.removeItem(carryKey);
  if (signedIn) identityChannel.postMessage("changed");
  if (location.hash === "#loginFailed") warn("登录未完成，请重新登录");
  if (!addressId()) history.replaceState(null, "", "/");
  identityChannel.onmessage = () => void updateAccount();
  window.addEventListener("popstate", () => void follow());
  window.addEventListener("identityChanged", () => void updateAccount());
  window.addEventListener("beforeunload", event => {
    // 画布收起后可能还在写入，写完前同样提醒。
    if (pendingBoards.size || unsettled) {
      event.preventDefault();
      event.returnValue = true;
    }
  });
  window.addEventListener("online", () => { if (!account.value) void updateAccount(); });
  window.addEventListener("pageshow", event => { if (event.persisted) void updateAccount(); });
  // 其他标签页可能增删过画布，回到列表时重新读取。
  document.addEventListener("visibilitychange", () => { if (!document.hidden && space.value && !current.value) void follow(); });
  void updateAccount(guests);
  const initial = revision;
  window.setTimeout(() => void showGuest(initial).catch(warn), 700);
});

// 账号查询较慢时先显示访客画布。地址里的画布不在访客分区时，等账号确认后再打开。
async function showGuest(ticket: number) {
  const id = addressId();
  if (space.value || ticket !== revision) return;
  if (id && !(await listBoards(owner(null))).some(item => item.id === id)) return;
  await showSpace(null, ticket, [], true);
}
</script>
