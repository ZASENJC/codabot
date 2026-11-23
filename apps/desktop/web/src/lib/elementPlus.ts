import { computed, type App } from "vue";
import { locale } from "@coda/i18n/vue";

export type ElementPlusBundle = {
  elementPlus: typeof import("element-plus");
  ElFocusTrap: unknown;
};

type ElementPlusWindow = typeof window & {
  ensureCodaElementPlus?: () => Promise<ElementPlusBundle>;
};

let appInstance: App | undefined;
let loading: Promise<ElementPlusBundle> | undefined;

export function registerElementPlusApp(app: App) {
  appInstance = app;
  (window as ElementPlusWindow).ensureCodaElementPlus = ensureElementPlus;
}

export function ensureElementPlus(): Promise<ElementPlusBundle> {
  return loading ??= Promise.all([
    import("element-plus"),
    import("element-plus/es/components/focus-trap/index"),
    import("element-plus/dist/index.css"),
    import("element-plus/theme-chalk/dark/css-vars.css"),
    import("@/assets/elementCompat.scss"),
    import("@coda/i18n/elementPlus"),
  ]).then(([elementPlus, { ElFocusTrap }, , , , { elementLocales }]) => {
    if (appInstance) {
      appInstance.use(elementPlus.default);
      elementPlus.provideGlobalConfig(
        computed(() => ({ locale: elementLocales[locale.value], zIndex: 2000 })),
        appInstance,
        true,
      );
    }
    return { elementPlus, ElFocusTrap };
  }).catch(error => {
    loading = undefined;
    throw error;
  });
}
