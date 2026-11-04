import { Router } from "express";
import { z } from "zod";
import { cloudAudioInputSchema, cloudImageInputSchema, cloudVideoInputSchema } from "@coda/media/validation";
import type { MediaGenerationRequest, MusicGenerationRequest } from "@coda/media/types";
import { musicInputSchema } from "@coda/music";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { TaskNotCreatedError } from "@/utils/cloud/tasks";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  projectId: cloudIdSchema, requestId: cloudIdSchema, mediaType: z.enum(["image", "video", "audio"]),
  modelId: z.string().min(1).max(256).regex(/^[^,\s]+$/), input: z.record(z.string(), z.json()), kind: z.literal("music").optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  const mediaSchema = input.mediaType === "image" ? cloudImageInputSchema : input.mediaType === "video" ? cloudVideoInputSchema : cloudAudioInputSchema;
  let request: MediaGenerationRequest | MusicGenerationRequest;
  if (input.kind === "music") {
    if (input.mediaType !== "audio" || input.input.modelId !== input.modelId) throw Object.assign(new Error("音乐模型或媒体类型不匹配"), { status: 400 });
    request = { kind: "music", input: musicInputSchema.parse(input.input) as MusicGenerationRequest["input"], requestId: input.requestId };
  } else request = { ...mediaSchema.parse(input.input), modelId: input.modelId };
  const runtime = u.cloud.runtime(req);
  const session = u.cloud.session(req);
  if (!("kind" in request)) for (const reference of [...(request.images ?? []), ...(request.videos ?? []), ...(request.audios ?? []),
    ...(request.firstFrame ? [request.firstFrame] : []), ...(request.lastFrame ? [request.lastFrame] : [])]) {
    runtime.assets.get(session.userId, input.projectId, reference.path, u.cloud.access(req, "read"));
  }
  try {
    res.status(202).json(success(await runtime.tasks.submit(session, input.projectId, input.requestId, input.mediaType, request, u.cloud.access(req, "produce"))));
  } catch (cause) {
    if (!(cause instanceof TaskNotCreatedError)) throw cause;
    res.status(cause.status).json(error(cause.message, { requestId: cause.requestId, taskNotCreated: true }, cause.status));
  }
});
