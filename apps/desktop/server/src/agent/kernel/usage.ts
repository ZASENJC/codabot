import { z } from "zod";

const num = z.number();
const counts = { input: num, output: num, cacheRead: num, cacheWrite: num };
export const usageSchema = z.object({ ...counts, totalTokens: num, cacheWrite1h: num.optional(), reasoning: num.optional(),
  cost: z.object({ ...counts, total: num, totalFromProvider: z.boolean().optional() }) });
