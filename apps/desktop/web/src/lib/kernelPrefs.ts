import { readonly, ref } from "vue";
import type { HarnessKernelFamily, HarnessKernelPrefs } from "@coda/contracts/harnessKernels";

const storageKey = "coda.harness.kernelPrefs";

/** 与 Harness 顶栏切换条同序。 */
export const kernelFamilies: readonly { id: HarnessKernelFamily; label: string }[] = [
  { id: "coda", label: "Coda" },
  { id: "agy", label: "Antigravity" },
  { id: "claudeCode", label: "Claude Code" },
  { id: "codex", label: "Codex" },
  { id: "dsh", label: "DeepSeek Harness" },
];

function clean(value: unknown): HarnessKernelPrefs {
  const raw = (value && typeof value === "object" ? value : {}) as { hidden?: unknown; default?: unknown };
  const listed = Array.isArray(raw.hidden) ? raw.hidden : [];
  const hidden = kernelFamilies.map(item => item.id).filter(id => listed.includes(id));
  // 至少留一个内核；隐藏的内核不能当默认。
  if (hidden.length === kernelFamilies.length) hidden.length = 0;
  const preferred = kernelFamilies.find(item => item.id === raw.default)?.id;
  return { hidden, default: preferred && !hidden.includes(preferred) ? preferred : "" };
}

function read(raw: string | null): HarnessKernelPrefs {
  try {
    return clean(raw ? JSON.parse(raw) : null);
  } catch {
    return clean(null);
  }
}

function load(): HarnessKernelPrefs {
  try {
    return read(localStorage.getItem(storageKey));
  } catch {
    return clean(null);
  }
}

const prefs = ref(load());
export const kernelPrefs = readonly(prefs);

function save(next: HarnessKernelPrefs) {
  prefs.value = clean(next);
  try {
    localStorage.setItem(storageKey, JSON.stringify(prefs.value));
  } catch { /* 存储不可用时只在本次运行内生效 */ }
}

export function setKernelShown(id: HarnessKernelFamily, shown: boolean) {
  const hidden = prefs.value.hidden.filter(item => item !== id);
  save({ ...prefs.value, hidden: shown ? hidden : [...hidden, id] });
}

export function setDefaultKernel(id: HarnessKernelFamily | "") {
  save({ ...prefs.value, default: id });
}

// Harness 可以开在独立窗口里：别的窗口改了设置后同步过来。
window.addEventListener("storage", event => {
  if (event.key === storageKey || event.key === null) prefs.value = read(event.newValue);
});
