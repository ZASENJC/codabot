import {
  botStatusReplyIntervalMs, botStatusReplyThresholdMs, botToolGroups, builtinToolPlugins,
  buildBotRuntimeContext, buildBotSystemPrompt, resolveBotPersona, buildFallbackStatusReply, buildIntentReview, buildLinkReview,
  buildMemoryExtraction, buildQqGroupMemoryExtraction, connectorBotToolPlugins, matchStandingGrant, coreBotToolPlugins,
  evaluateProgressNote, extractShortStatusReplies, formatRelayMessage,
  maxCharacterCardBytes, memoryAccess, namedByOwner, parseBotIntro, parseCharacterCard, parseIntentReview, parseLinkReview,
  parseMemoryExtraction, pickBotAvatar, readOnlyTools, replaceCardMacros, reviewCodes, reviewToolCall, splitThinkingChain, stripThinkingChain,
  summarizeBotProgress, toolsForSender,
} from "./src/index.ts";

export const policyVersion = 1;

function characterCard(input) {
  if (typeof input.text === "string") return parseCharacterCard(input.text, input.fileName);
  if (typeof input.base64 !== "string") throw new TypeError("角色卡的 Base64 无效");
  if (input.base64.length > 4 * Math.ceil(maxCharacterCardBytes / 3)) {
    throw new Error("角色卡文件不能超过 20MB");
  }
  const bytes = Uint8Array.fromBase64(input.base64);
  return parseCharacterCard(bytes, input.fileName, globalThis.codaInflateBytes);
}

function review(input) {
  const operations = new Set(input.readonlyOperations);
  const byKind = new Map(Object.entries(input.builtinNames).map(([kind, names]) => [
    kind, new Set(names.map(name => name.trim().toLowerCase())),
  ]));
  const result = reviewToolCall(input.name, input.params, input.mode, {
    workspace: input.workspace,
    home: input.home,
    protectedPluginPaths: input.protectedPluginPaths,
    isBuiltinTeamContext: input.isBuiltinTeamContext,
    tainted: input.tainted === true,
    remoteOrigin: input.remoteOrigin === true,
    isReadOnlyAppOperation: name => operations.has(name),
    // 原审查已检查静态内置名；此处补上本次调用时宿主登记的同类名字。
    isBuiltinPlugin: (kind, name) => byKind.get(kind)?.has(name.trim().toLowerCase()) === true,
  });
  // 只有「需要授权」这一档带风险编码，供权限连接器匹配长期授权；硬性禁止与必须逐次确认不带。
  if (result.allow || result.blocked || result.requireConfirmation) return result;
  return { ...result, codes: reviewCodes(input.name, input.params, { workspace: input.workspace }) };
}

// Work 已保存的旧模板先处理单层条件，再插值；默认全文由宿主注入。
function workPrompt({ defaultPrompt, savedPrompt, hasTools }) {
  const saved = savedPrompt?.trim();
  if (!saved) {
    const noTools = "# No tools\nNo tools are available in this session. Answer in text only, and never claim to have looked anything up, read files or changed the project.";
    return hasTools ? defaultPrompt : `${defaultPrompt}\n\n${noTools}`;
  }
  const values = {
    skills: false,
    tools: hasTools ? "Tool definitions are provided with each request." : "",
    guidelines: "",
    environment: "Call runtimeInfo for the current date, time zone and platform.",
  };
  return saved
    .replace(/{{([#^])(\w+)}}([\s\S]*?){{\/\2}}/g, (_, condition, key, content) => Boolean(values[key]) === (condition === "#") ? content : "")
    .replace(/{{(\w+)}}/g, (_, key) => {
      const value = values[key];
      // 旧模板也能引用对象原型的函数名；保留 Bun 对这些占位符的单行显示。
      return typeof value === "function" ? `function ${value.name}() { [native code] }` : String(value ?? "");
    });
}

export function callBot(op, input) {
  if (input === null || typeof input !== "object" || Array.isArray(input)) {
    throw new TypeError("策略输入必须是对象");
  }
  switch (op) {
    case "prompt":
      if (input.personaOnly === true) return resolveBotPersona(input).persona;
      return { systemPrompt: buildBotSystemPrompt(input), runtimeContext: buildBotRuntimeContext(input) };
    case "workPrompt":
      return workPrompt(input);
    case "senderTools":
      return toolsForSender(input.tools, input.sender).map(tool => tool.name);
    case "matchStandingGrant":
      return matchStandingGrant(input.grants, input.call, input.scopes);
    case "botToolPolicy":
      return { botToolGroups, builtinToolPlugins, connectorBotToolPlugins, coreBotToolPlugins, readOnlyTools };
    case "memoryAccess":
      return memoryAccess(input);
    case "buildMemoryExtraction":
      // 首个作用域出现在提示词示例中，保留宿主给出的可写作用域顺序。
      return buildMemoryExtraction(
        input.summary,
        Object.fromEntries(input.scopes.map(item => [item.scope, item.meaning])),
        input.existing,
        input.restricted || input.slice
          ? { restricted: input.restricted === true, slice: input.slice === true }
          : undefined,
      );
    case "buildQqGroupMemoryExtraction":
      return buildQqGroupMemoryExtraction(input.summary, input.group, input.existing, {
        rules: input.rules === true,
        ephemeral: input.ephemeral === true,
      });
    case "parseMemoryExtraction":
      return parseMemoryExtraction(input.text);
    case "namedByOwner":
      return namedByOwner(input.owner, input.call);
    case "buildIntentReview":
      return buildIntentReview(input.owner, input.call);
    case "parseIntentReview":
      return parseIntentReview(input.text);
    case "buildLinkReview":
      return buildLinkReview(input);
    case "parseLinkReview":
      return parseLinkReview(stripThinkingChain(input.text));
    case "parseCharacterCard":
      return characterCard(input);
    case "replaceCardMacros":
      return replaceCardMacros(input.text, input);
    case "formatRelayMessage":
      return formatRelayMessage(input.source, input.content);
    case "splitThinkingChain":
      return splitThinkingChain(input.text);
    case "stripThinkingChain":
      return stripThinkingChain(input.text);
    case "extractShortStatusReplies":
      return extractShortStatusReplies(input.text);
    case "buildFallbackStatusReply":
      return buildFallbackStatusReply(input.activeToolName);
    case "summarizeBotProgress":
      return summarizeBotProgress(input.text, { explicitOnly: input.explicitOnly });
    case "statusTiming":
      return { thresholdMs: botStatusReplyThresholdMs, intervalMs: botStatusReplyIntervalMs };
    case "progressNote": {
      const evaluated = evaluateProgressNote(input.state, input.steps, input.elapsedMs, input.allowStatusReply, input);
      return { note: evaluated.note ?? null, state: evaluated.state };
    }
    case "review":
      return review(input);
    case "parseBotIntro":
      return parseBotIntro(input.text);
    case "pickBotAvatar":
      return pickBotAvatar(input.used);
    default:
      throw new TypeError("未知策略操作");
  }
}
