import { z } from "zod";

export const identityLoginSchema = z.strictObject({
  username: z.string().trim().min(1).max(256),
  password: z.string().min(1).max(1024),
  turnstileToken: z.string().min(1).max(8192).optional(),
});
export const identityRegistrationSchema = identityLoginSchema.extend({
  email: z.email().max(254).optional(),
  verificationCode: z.string().trim().min(1).max(128).optional(),
});
export const identityVerificationSchema = z.strictObject({
  method: z.string().min(1).max(64),
  code: z.string().trim().min(1).max(8192),
});
