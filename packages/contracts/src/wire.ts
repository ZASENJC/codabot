import { z } from "zod";

export const wireJsonSchema = z.json().meta({ id: "JsonValue" });
