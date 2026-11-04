import type { z } from "zod";
import type { musicDraftSchema, musicInputSchema, musicModelCapabilitiesSchema } from "./validation";
import type { musicOperations } from "./operations";

export type MusicOperation = typeof musicOperations[number]["op"];
export type MusicDraft = Omit<z.infer<typeof musicDraftSchema>, "op"> & { op: MusicOperation };
export type MusicSource = NonNullable<MusicDraft["sources"]>[number];
export type MusicModelCapabilities = Omit<z.infer<typeof musicModelCapabilitiesSchema>, "operations"> & { operations: MusicOperation[] };
export type MusicInput = Omit<z.infer<typeof musicInputSchema>, "op"> & { op: MusicOperation };
