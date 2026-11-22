import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "askUser",
  entry: "src/v2.ts",
  outDir: "../../../build/toolsV2",
  capabilities: { services: ["question"] },
  displayName: "提问器",
  description: "一次向用户提出一个或多个问题，支持回答或跳过本次提问。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  prompt: `Keep questions short and specific; merge related questions into one askUser call. Fields may be left empty by default; do not mark every field required.
A parameter validation error means the form was not created: read the returned error, fix the arguments and call askUser again. Do not ask the user to debug technical errors, and do not treat a failed call as answered, skipped or authorized.
Wait for the user to submit or explicitly skip; never simulate answers or treat inaction as a skip. skipped: true only means the user skipped this question set; for multi-question forms, values contains only submitted answers. If ordinary supplementary info is skipped or partly unanswered, continue with what you have and reasonable assumptions; if required info that cannot be inferred is missing, state the specific limitation. If a stage confirmation is skipped, keep current results, pause work that depends on that decision, do not auto-approve the stage, and do not re-ask in a loop. Skipping, cancelling or not answering never means consent or authorization. Do not interrupt work for details you can reasonably infer. Always include a final free-text "other" field so the user can add information.`,
  configRules: [],
  components: { askUser: "src/questionCard.vue" },
}, import.meta.url);
