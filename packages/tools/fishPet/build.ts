import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "fishPet",
  displayName: "大肥鱼桌宠",
  description: "大肥鱼桌面伴侣与电子养成工具，支持工作状态联动、Token 投喂升级、摸头戳脸互动、傲娇台词气泡、对话内动态桌宠卡片与本地悬浮伴侣窗口。",
  prompt: `使用 fishPet 工具与桌面伴侣“大肥鱼”联动互动、投喂 Token 小鱼干或同步当前任务状态。
- 查看大肥鱼饱食度、心情、精力、等级与累计投喂 Token 时调用 action="status"。
- 主人投喂小鱼干、奖励大肥鱼或完成大任务后犒劳自己时调用 action="feed"，可传入 tokens 数量与 foodLabel 食物名称。
- 主人想摸摸头、戳戳脸、看大肥鱼吐泡泡或哄睡叫醒时调用 action="interact"（interactionType 支持 pat/poke/bubble/nap/wake）。
- 需要切换大肥鱼表情或说傲娇台词时调用 action="setMood" 或 action="sayBubble"。
- 同步当前工作或冲浪状态时调用 action="activity"（支持 thinking/reading/writing/executing/idle/surfingQq/surfingBili）。
- 主人想打开或收起透明角色桌宠时调用 action="openOverlay" 或 action="closeOverlay"；桌宠是独立角色，没有常驻状态面板。`,
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  components: { fishPet: "src/fishPetCard.vue" },
  configRules: [
    {
      type: "input",
      field: "petName",
      title: "桌宠昵称",
      value: "大肥鱼",
      props: {
        placeholder: "默认：大肥鱼",
      },
      info: "桌面伴侣与状态卡片中显示的宠物名称。",
    },
    {
      type: "inputNumber",
      field: "appetiteRate",
      title: "胃口消耗速率",
      value: 5,
      props: { min: 1, max: 20, step: 1 },
      info: "每小时自然消耗的饱食度基准值（1-20，默认 5）。",
    },
    {
      type: "switch",
      field: "autoOverlay",
      title: "自动开启桌宠",
      value: false,
      info: "调用大肥鱼工具时自动显示透明角色桌宠。"
    },
    {
      type: "inputNumber",
      field: "overlayPort",
      title: "本地伴侣窗端口",
      value: 19830,
      props: { min: 1024, max: 65535, step: 1 },
      info: "本地轻量桌宠悬浮页监听的 127.0.0.1 端口号（默认 19830）。",
    },
  ],
}, import.meta.url);
