import { Router } from "express";
import { validateFields } from "@/lib/middleware";
import { cloudAiInputSchema } from "@/utils/cloud/ai";
import { streamCloudAi } from "@/utils/cloud/aiStream";

export default Router().post("/", validateFields(cloudAiInputSchema.shape), async (req, res, next) => {
  await streamCloudAi(req, res, next, cloudAiInputSchema.parse(req.body));
});
