import type { Locale } from "./index";
import zhCn from "./elementPlus/zhCn.json";
import zhTw from "./elementPlus/zhTw.json";
import en from "./elementPlus/en.json";
import ja from "./elementPlus/ja.json";
import ko from "./elementPlus/ko.json";
import ru from "./elementPlus/ru.json";

export const elementLocales = {
  "zh-CN": zhCn, "zh-TW": zhTw, en, ja, ko, ru,
} satisfies Record<Locale, typeof en>;
