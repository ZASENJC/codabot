import { Router } from "express";
import { basename } from "node:path";
import { z } from "zod";
import { rm, unlink } from "@coda/file";
import { thinkingLevels } from "@coda/contracts/modelReasoning";
import { allBotAvatarIds, botPresetIds, getBotPreset, maxPersonaLength, parseCharacterCard, pickBotAvatar } from "@coda/bot";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { getRuntimePlatform } from "@/lib/platform";

const maxAvatarBase64Length = Math.ceil(u.bot.maxBotAvatarBytes / 3) * 4 + 128;

// 新建 bot 或群聊：名称由用户手动输入，是它的身份；群聊的成员必须是已有的单个 bot；模型是新建页选定的，之后在对话里随时可换。
const inputSchema = z.object({
  name: z.string().trim().min(1).max(40),
  preset: z.enum(botPresetIds).optional(),
  persona: u.bot.botPersonaSchema.optional(),
  cardPath: z.string().trim().min(1).max(1024).optional(),
  avatar: z.enum(allBotAvatarIds).optional(),
  avatarDataBase64: z.string().trim().min(1).max(maxAvatarBase64Length).optional(),
  workspace: z.string().trim().min(1).max(4096).optional(),
  members: z.array(u.bot.botFileSchema).min(2).max(12).optional(),
  modelId: z.string().min(1).max(256).optional(),
  thinkingLevel: z.enum(thinkingLevels).optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { name, preset: presetId, persona, cardPath, avatar, avatarDataBase64, workspace, members, modelId, thinkingLevel } = inputSchema.parse(req.body);
  if (members && getRuntimePlatform().mobile) throw Object.assign(new Error("手机首版只支持独立聊天，群聊协作请在电脑端使用"), { status: 403 });
  if (avatar && avatarDataBase64) {
    throw Object.assign(new Error("新建 Coda 时 avatar 与 avatarDataBase64 不能同时提供"), { status: 400 });
  }
  if (members && (avatar || avatarDataBase64)) {
    throw Object.assign(new Error("群聊使用成员的头像，不支持直接设置群头像"), { status: 400 });
  }
  const preparedAvatar = !members && avatarDataBase64
    ? await u.bot.prepareCustomBotAvatar(u.bot.decodeBotAvatarBase64(avatarDataBase64))
    : undefined;
  const home = await u.bot.botHome();
  const preset = !members && presetId ? getBotPreset(presetId) : undefined;
  if (members || preset) {
    const registry = await u.bot.readBotRegistry(home);
    if (members) {
      if (new Set(members).size !== members.length) {
        throw Object.assign(new Error("群聊成员必须是不重复的已有 Coda，请刷新后重试"), { status: 400 });
      }
      const checked = await Promise.all(members.map(memberFile => u.bot.readBot(home, memberFile, registry)));
      if (checked.some(bot => !bot || Boolean(bot.members))) {
        throw Object.assign(new Error("群聊成员必须是不重复的已有 Coda，请刷新后重试"), { status: 400 });
      }
    }
    if (preset) {
      for (const [candidateFile, meta] of Object.entries(registry.bots)) {
        if (meta.members || meta.preset !== preset.id) continue;
        const existing = await u.bot.readBot(home, candidateFile, registry);
        if (existing) {
          throw Object.assign(new Error(`「${preset.defaultName}」预设只能创建一个，已存在会话「${existing.name}」`), { status: 409 });
        }
      }
    }
  }
  let resolvedPersona = !members && !preset ? persona?.trim() : undefined;
  let finalName = name;
  if (!members && !preset && cardPath) {
    const { path: resolvedCardPath, bytes } = await u.bot.resolveCharacterCardFile(home, undefined, cardPath);
    const parsedCard = await parseCharacterCard(bytes, basename(resolvedCardPath));
    resolvedPersona = resolvedPersona
      ? `${parsedCard.persona}\n\n### 补充要求\n${resolvedPersona}`.slice(0, maxPersonaLength).trim()
      : parsedCard.persona;
    if (!finalName && parsedCard.name) finalName = parsedCard.name;
  }
  const { file } = await u.agent.createAgentConversation(home, undefined, modelId ? { modelId, thinkingLevel } : undefined);
  const { path } = await u.workspaceFile.resolveWorkspacePath(home, `.agent/sessions/${file}`);
  await u.agent.renameAgentSession(home, path, finalName);
  const { directory: botDir } = await u.bot.ensureBotDirectory(home, file);
  let savedRegistry: Awaited<ReturnType<typeof u.bot.readBotRegistry>>;
  try {
    const normalizedWorkspace = !members && workspace
      ? await u.bot.normalizeBotWorkspace(
        home,
        file,
        u.bot.expandTildeDirectory(workspace),
        target => u.workspace.resolveWorkspace(req, target),
      )
      : null;
    let cleanedOrphanPreset = false;
    // 群聊用成员的头像；选了预设时写入预设标识、专属形象、开场推荐与默认绑定的插件表；普通单个 Coda 不强制绑定插件，未自选头像时随机分一个现有 Coda 里用得最少的形象头像。
    savedRegistry = await u.bot.updateBotRegistry(
      home,
      async registry => {
        if (preset) {
          for (const [otherFile, otherMeta] of Object.entries(registry.bots)) {
            if (otherFile === file || otherMeta.members || otherMeta.preset !== preset.id) continue;
            const existing = await u.bot.readBot(home, otherFile, registry);
            if (existing) {
              throw Object.assign(new Error(`「${preset.defaultName}」预设只能创建一个，已存在会话「${existing.name}」`), { status: 409 });
            }
            u.bot.forgetBot(registry, otherFile);
            cleanedOrphanPreset = true;
          }
          u.bot.releaseExclusivePluginsFromOthers(registry, file, preset.plugins.tools);
        }
        if (preparedAvatar) {
          await u.bot.writePreparedBotAvatar(home, preparedAvatar);
        }
        const chosenAvatar = preparedAvatar?.relativePath ?? avatar;
        const workspaceField = normalizedWorkspace ? { workspace: normalizedWorkspace } : {};
        registry.bots[file] = members
          ? { members, timers: [] }
          : preset
          ? { preset: preset.id, avatar: chosenAvatar ?? preset.avatar, intro: preset.intro, plugins: { tools: [...preset.plugins.tools], skills: [...preset.plugins.skills] }, ...workspaceField, timers: [] }
          : { avatar: chosenAvatar ?? pickBotAvatar(Object.values(registry.bots).map(meta => meta.avatar)), ...(resolvedPersona ? { persona: resolvedPersona } : {}), ...workspaceField, timers: [] };
        return registry;
      },
      validated => cleanedOrphanPreset ? u.bot.pruneUnusedBotAvatars(home, validated) : undefined,
    );
  } catch (error) {
    await unlink(path).catch(() => {});
    await rm(botDir, { recursive: true, force: true }).catch(() => {});
    throw error;
  }
  const created = await u.bot.readBot(home, file, savedRegistry);
  if (!created) throw Object.assign(new Error("Coda 不存在，请刷新列表"), { status: 404 });
  res.json(success(created));
});
