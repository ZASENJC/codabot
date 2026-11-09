import { Router } from "express";
import { z } from "zod";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const httpsLanAddressSchema = z.string().max(128).regex(/^https:\/\/(?:\d{1,3}\.){3}\d{1,3}:\d{1,5}$/);
const lanCertificateSchema = z
  .string()
  .min(128)
  .max(8192)
  .regex(/^-----BEGIN CERTIFICATE-----[\r\n]+[\s\S]+[\r\n]+-----END CERTIFICATE-----[\r\n]*$/);

const relayDeviceMetaSchema = z.object({
  deviceId: z.uuid(),
  name: z.string().min(1).max(120),
  platform: z.string().max(40).optional(),
  appVersion: z.string().max(64).optional(),
  enabled: z.boolean().optional(),
  primary: z.boolean().optional(),
  primaryDirectory: z.string().max(4096).optional(),
  lanAddresses: z.array(z.string().max(128)).max(16).optional(),
  lanCertificate: z.string().max(8192).optional(),
  updatedAt: z.number(),
});

export default Router().get("/", (req, res) => {
  const runtime = u.cloud.runtime(req);
  const { userId } = u.cloud.session(req);
  const live = runtime.relay.list(userId);
  const byId = new Map(live.map(item => [item.id, item]));
  const rawSettings = runtime.workbenchSettings.get(userId);
  const rawMeta = rawSettings && typeof rawSettings === "object" ? (rawSettings as Record<string, unknown>).relayDevicesMeta : undefined;
  const now = Date.now();
  const hasOnlinePrimary = live.some(item => item.online && item.primary);
  if (rawMeta && typeof rawMeta === "object" && !Array.isArray(rawMeta)) {
    for (const val of Object.values(rawMeta)) {
      const parsed = relayDeviceMetaSchema.safeParse(val);
      if (!parsed.success || now - parsed.data.updatedAt >= 7 * 24 * 3600_000) continue;
      const meta = parsed.data;
      const validCert = meta.lanCertificate && lanCertificateSchema.safeParse(meta.lanCertificate.trim()).success
        ? meta.lanCertificate.trim()
        : undefined;
      const httpsAddresses = validCert
        ? (meta.lanAddresses ?? []).filter(addr => httpsLanAddressSchema.safeParse(addr).success)
        : [];
      const existing = byId.get(meta.deviceId);
      if (existing) {
        if (!existing.appVersion && meta.appVersion) existing.appVersion = meta.appVersion;
        if (!existing.primaryDirectory && meta.primaryDirectory) existing.primaryDirectory = meta.primaryDirectory;
        if (!existing.lanCertificate && validCert) existing.lanCertificate = validCert;
        if (!existing.lanAddresses.length && existing.lanCertificate && httpsAddresses.length) {
          existing.lanAddresses = httpsAddresses;
        }
      } else {
        byId.set(meta.deviceId, {
          id: meta.deviceId,
          name: meta.name,
          appVersion: meta.appVersion ?? "",
          online: false,
          enabled: false,
          primary: !hasOnlinePrimary && meta.primary === true,
          primaryDirectory: meta.primaryDirectory ?? "",
          lanAddresses: [],
          ...(validCert ? { lanCertificate: validCert } : {}),
          lastSeenAt: meta.updatedAt,
        });
      }
    }
  }
  const merged = [...byId.values()].sort(
    (left, right) => Number(right.primary) - Number(left.primary) || Number(right.online) - Number(left.online) || right.lastSeenAt - left.lastSeenAt,
  );
  res.json(success(merged));
});
