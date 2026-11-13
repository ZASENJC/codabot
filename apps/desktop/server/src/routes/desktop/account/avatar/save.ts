import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const maxAvatarBase64Length = Math.ceil(u.desktopAccountAvatar.maxAccountAvatarBytes / 3) * 4 + 128;

const schema = z.strictObject({
  action: z.enum(["set", "reset"]).optional(),
  dataBase64: z.string().trim().min(1).max(maxAvatarBase64Length).optional(),
});

export default Router().post("/", validateFields(schema.shape, "body"), async (req, res) => {
  u.desktopAccount.guard(req);
  res.json(success(await u.desktopAccountAvatar.saveAvatar(schema.parse(req.body))));
});
