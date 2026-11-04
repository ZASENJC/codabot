import type { Request, Response, NextFunction } from "express";
import { z } from "zod";
import { error } from "./response";
import { t, translateMessage, validationOptions } from "./i18n";

export function validateFields(
  shape: Record<string, z.ZodType>,
  source: "body" | "query" | "params" = "body", // 默认校验 body
  { logErrors = false }: { logErrors?: boolean } = {},
) {
  const schema = z.object(shape);

  return (req: Request, res: Response, next: NextFunction) => {
    const parseResult = schema.safeParse(req[source], validationOptions());
    if (!parseResult.success) {
      const errors = parseResult.error.issues.map(issue => t`字段 ${issue.path.join(".")} ${translateMessage(issue.message)}`);
      if (logErrors) console.error(errors);
      return res.status(400).json(error("参数错误", errors));
    }
    next();
  };
}
