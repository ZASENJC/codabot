<template>
  <syncDialog :request="request" @close="request = null" />
  <syncDetail />
  <syncSettings />
  <gitReview />
  <linkDialog />
  <linkPanel />
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { onSyncDialogRequest, type SyncDialogRequest } from "../syncEntry";
import gitReview from "../git/gitReview.vue";
import linkDialog from "../link/linkDialog.vue";
import linkPanel from "../link/linkPanel.vue";
import syncDetail from "./syncDetail.vue";
import syncDialog from "./syncDialog.vue";
import syncSettings from "./syncSettings.vue";
import { useSyncStore } from "./syncStore";

// 同步界面的弹窗层：挂在远程面板里，统一接收「开启同步到本地」请求。
const store = useSyncStore();
const request = ref<SyncDialogRequest | null>(null);
let unregister: (() => void) | undefined;

onMounted(() => {
  unregister = onSyncDialogRequest(next => { request.value = next; });
  if (!store.loaded.value) void store.load();
});
onBeforeUnmount(() => unregister?.());
</script>
