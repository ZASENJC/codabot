import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "fishPet",
  displayName: "大肥鱼桌宠",
  description: "大肥鱼桌面伴侣与电子养成工具，支持工作状态联动、Token 投喂升级、摸头戳脸互动、傲娇台词气泡、对话内动态桌宠卡片与本地悬浮伴侣窗口。",
  prompt: `Use the fishPet tool to interact with the desktop companion 大肥鱼 (Big Fat Fish), feed it Token fish snacks, or sync the current task state.
- To check satiety, mood, energy, level and total Tokens fed, call action="status".
- When the owner feeds or rewards the pet, or celebrates finishing a big task, call action="feed" with optional tokens and foodLabel.
- To pat its head, poke its face, watch it blow bubbles, or put it to sleep / wake it, call action="interact" (interactionType: pat/poke/bubble/nap/wake).
- To change its expression or have it say a tsundere line, call action="setMood" or action="sayBubble".
- To sync current work or browsing state, call action="activity" (thinking/reading/writing/executing/idle/surfingQq/surfingBili).
- To open or hide the transparent desktop pet, call action="openOverlay" or action="closeOverlay"; the pet is a standalone character with no persistent status panel.`,
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  components: { fishPet: "src/fishPetCard.vue" },
  entry: "src/v2.ts",
  outDir: "../../../build/toolsV2",
  capabilities: {
    services: ["companionWindow"],
  },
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
      info: "调用大肥鱼工具时自动显示透明角色桌宠。",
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
