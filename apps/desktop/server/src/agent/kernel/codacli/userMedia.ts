import { createHash } from "node:crypto";
import { z } from "zod";
import { realpath } from "@coda/file";
import type { HostHistory } from "@coda/agent-kernel";
import type { AgentMention } from "@coda/contracts/agent/types";
import type { KernelContent } from "@coda/contracts/kernelEvent";
import { getAgentImageReference, saveAgentImage, type AgentImageReference } from "@/agent/runtime/imageAttachments";
import { agentMentionsSchema } from "@/agent/runtime/mentions";
import { agentAttachmentsSchema } from "@/agent/runtime/sessions";
import { readReference } from "@/utils/media/storage";
import type { projectedEntries } from "../historyProjection";

const mediaRecord = z.object({ messageId: z.string(), attachments: agentAttachmentsSchema, mentions: agentMentionsSchema.optional(), imageSnapshots: z.array(z.unknown()).optional() });
const videoMentionUnsupported = () => Object.assign(new Error("视频提及暂不随消息发送。请改为添加视频附件，或提供需要分析的画面截图。"), { status: 422 });
const mixedMedia = () => Object.assign(new Error("图片提及与音频、视频附件请分两条消息发送。"), { status: 422 });

/** 音频、视频附件随用户消息作为工作区路径引用块发送，模型收到占位文字。 */
export const isMediaAttachment = (file: { mimeType: string }) => /^(audio|video)\//.test(file.mimeType);

export function checkMediaTypes(mentions: AgentMention[], attachments: { mimeType: string }[]) {
  if (mentions.some(item => item.dataType === "VIDEO")) throw videoMentionUnsupported();
  // ACT: 用户图片按“单段文字的用户消息”逐请求重放，带音视频块的消息不是单段文字。需要同条混发时再让重放匹配多块消息。
  if (attachments.some(isMediaAttachment) && mentions.some(item => item.dataType === "IMAGE" || item.dataType === "MASK")) throw mixedMedia();
}

export async function snapshotUserImages(cwd: string, mentions: AgentMention[], signal?: AbortSignal) {
  const snapshots: AgentImageReference[] = [];
  const images = mentions.filter(item => item.dataType === "IMAGE" || item.dataType === "MASK");
  if (!images.length) return snapshots;
  const workspace = await realpath(cwd);
  for (const item of images) {
    const value = item.value as { url: string; mimeType: string }; // agentMentionsSchema 已核验。
    const image = await readReference(workspace, { path: value.url, mimeType: value.mimeType }, "image", signal);
    snapshots.push((await saveAgentImage(workspace, { type: "image", data: image.data, mimeType: image.mimeType }, item.id, signal)).codaImage);
  }
  return snapshots;
}

type UserTarget = { userTextHash: string; occurrence: number; matches: number };
export type UserMedia = UserTarget & { messageIndex: number; references: AgentImageReference[] };
export type UserMediaOverride = UserTarget & { images: ({ image: Extract<KernelContent, { type: "image" }>; note?: string } | { offloadedPath: string })[] };

export async function userMedia(history: HostHistory, entries: ReturnType<typeof projectedEntries>, cwd: string, signal: AbortSignal): Promise<UserMedia[]> {
  const users = new Map(entries.flatMap(({ entry, message }, messageIndex) => message.role === "user" ? [[entry.id, { message, messageIndex }] as const] : []));
  // 内核降级后的自定义消息也可能是同文 user。原生端必须复核匹配总数，存在歧义就拒绝。
  const equalTexts = new Map<string, string[]>();
  for (const [id, { message }] of users) {
    const content = message.content;
    const text = typeof content === "string" ? content : content.length === 1 && content[0]?.type === "text" ? content[0].text : undefined;
    if (text === undefined) continue;
    const ids = equalTexts.get(text) ?? [];
    ids.push(id);
    equalTexts.set(text, ids);
  }
  const results: UserMedia[] = [];
  const seen = new Set<string>();
  for (const row of history.getBranch()) {
    if (row.type !== "custom" || (row.customType !== "codaAttachments" && row.customType !== "codaUserMessage")) continue;
    const id = z.object({ messageId: z.string() }).parse(row.data).messageId;
    const user = users.get(id);
    if (!user) continue;
    const { attachments, mentions = [], imageSnapshots } = mediaRecord.parse(row.data);
    checkMediaTypes(mentions, attachments);
    const images = mentions.filter(item => item.dataType === "IMAGE" || item.dataType === "MASK");
    if (!images.length) continue;
    const original = history.getEntry(id);
    const content = user.message.content;
    const text = typeof content === "string" ? content : content.length === 1 && content[0]?.type === "text" ? content[0].text : undefined;
    if (text === undefined || original?.type !== "message" || original.message.role !== "user" || seen.has(id)) {
      throw new Error("用户媒体需要绑定到唯一的单段文字消息，此分支无法安全重放。请重新发送附件或提及。");
    }
    // 被 context_edit 替换的用户消息不能重新带入原先移除的附件。
    if (user.message !== original.message) throw new Error("此分支改写过含媒体的用户消息，请重新发送该消息及其引用。");
    seen.add(id);
    const saved = imageSnapshots ?? await snapshotUserImages(cwd, images, signal);
    if (saved.length !== images.length) throw new Error("用户图片快照与提及数量不一致");
    const references = saved.map((item, index) => {
      const ref = getAgentImageReference({ type: "text", text: "", codaImage: item });
      if (!ref || ref.id !== images[index]!.id) throw new Error("用户图片快照与原始提及不匹配");
      return { ...ref, id: `user:${row.id}:0:${index}` };
    });
    const ids = equalTexts.get(text)!;
    results.push({ messageIndex: user.messageIndex, userTextHash: createHash("sha256").update(text).digest("hex"), occurrence: ids.indexOf(id), matches: ids.length, references });
  }
  return results;
}
