import { ref, watch } from "vue";

const enabledKey = "coda.news.drawerEnabled";
const positionKey = "coda.news.drawerPosition";

export const newsDrawerEnabled = ref(true);
export const newsDrawerPosition = ref({ left: false, ratio: 0.5 });

try {
  newsDrawerEnabled.value = localStorage.getItem(enabledKey) !== "0";
  const saved = JSON.parse(localStorage.getItem(positionKey) ?? "null");
  if (typeof saved?.left === "boolean" && Number.isFinite(saved.ratio) && saved.ratio >= 0 && saved.ratio <= 1) {
    newsDrawerPosition.value = { left: saved.left, ratio: saved.ratio };
  }
} catch { /* 本地存储不可用时仍允许在当前窗口调整。 */ }

watch(newsDrawerEnabled, enabled => {
  try { localStorage.setItem(enabledKey, enabled ? "1" : "0"); } catch { /* 仅当前窗口生效 */ }
});

watch(newsDrawerPosition, position => {
  try { localStorage.setItem(positionKey, JSON.stringify(position)); } catch { /* 仅当前窗口生效 */ }
});
