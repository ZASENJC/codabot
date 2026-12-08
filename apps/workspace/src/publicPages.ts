// 对外匿名公开页：只读文档 (/p/:slug) 与匿名调研表单 (/f/:slug、/f/:slug/submit)。
// 采用与设计规范 v3.0 一致的冷中性极简 HTML，严格防范 XSS 与越权信息泄露，绝不读取 X-Forwarded-For / X-Real-IP。

import { readMetaMap } from "./bootstrap";
import { bytesToHex, constantTimeEqualHex, hashIp, hmacSign, hmacVerify, newId, sha256Hex } from "./crypto";
import {
  normalizeSurveyFieldType,
  normalizeSurveyOptions,
  type DocumentRow,
  type SurveyFieldDefinition,
  type SurveyRow,
} from "./domainOps";
import {
  ApiError,
  baseSecurityHeaders,
  htmlResponse,
  jsonError,
  jsonOk,
  maxPublicSubmitBytes,
  readLimitedBytes,
  safeJsonParse,
} from "./http";
import { escapeHtml, renderMarkdownToSafeHtml } from "./markdown";
import { checkRateLimit, extractClientIp } from "./rateLimit";
import { deleteAttachments, isR2Enabled, uploadAttachment } from "./storage";
import { decodeCoverBytes, readSurveyCover } from "./surveyCover";
import type { D1Database, Env } from "./workerTypes";

export interface PublicDocConfig {
  enabled?: boolean;
  passwordHash?: string;
  passwordSalt?: string;
  expiresAt?: number | null;
  noindex?: boolean;
}

const pageStyles = `
  /* 取值对齐设计规范 v3.0（@coda/tokens）：冷中性底、Coda Blue 只用于输入光标与键盘焦点、墨色主按钮；
     链接是主文字加 35% 下划线；卡片与输入框不画描边，层级靠表面明度，输入聚焦只换底板。本页由 Worker 独立输出，不导入 tokens 包。 */
  :root {
    color-scheme: light dark;
    --bg: #f4f6f8;
    --card: #ffffff;
    --surface: rgba(20, 23, 29, 0.04);
    --fill: rgba(20, 23, 29, 0.065);
    --inputFocus: rgba(20, 23, 29, 0.03);
    --ink: #14171d;
    --onInk: #f4f6f8;
    --muted: #686d77;
    --line: #dde0e4;
    --brand: #2f8adc;
    --infoTint: #f0f8ff;
    --infoText: #246eb7;
    --danger: #b3241f;
    --dangerTint: #fef0ed;
  }
  @media (prefers-color-scheme: dark) {
    :root {
      --bg: #0d0e11;
      --card: #17181c;
      --surface: rgba(231, 233, 238, 0.05);
      --fill: rgba(231, 233, 238, 0.08);
      --inputFocus: #303338;
      --ink: #e7e9ee;
      --onInk: #0d0e11;
      --muted: #8c919a;
      --line: #33353b;
      --brand: #86c5fa;
      --infoTint: #132643;
      --infoText: #a7d5fe;
      --danger: #feaba0;
      --dangerTint: #3e1511;
    }
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    padding: 32px 16px 64px;
    background: var(--bg);
    color: var(--ink);
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Noto Sans SC", sans-serif;
    line-height: 1.68;
  }
  .wrap { max-width: 760px; margin: 0 auto; }
  .card {
    background: var(--card);
    border-radius: 16px;
    padding: 28px 28px 32px;
  }
  /* 公开页顶栏：左上角品牌，右上角两行说明（右对齐、次要色），与标题分开。 */
  .pageHead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 18px;
  }
  .brandMark {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
    margin: -4px -6px;
    padding: 4px 6px;
    border-radius: 10px;
    color: var(--ink);
    font-size: 15px;
    font-weight: 600;
    line-height: 1.3;
    text-decoration: none;
    transition: background-color 120ms ease;
  }
  .brandMark:hover, .brandMark:focus-visible { outline: none; background: var(--surface); }
  .brandMark img { display: block; width: 28px; height: 28px; border-radius: 0; }
  /* 调研头图：贴卡片顶边铺满，最高 320px，超出部分居中裁切。 */
  .surveyCover {
    display: block;
    width: calc(100% + 56px);
    max-width: none;
    height: auto;
    max-height: 320px;
    margin: -28px -28px 24px;
    object-fit: cover;
    border-radius: 16px 16px 0 0;
  }
  .pageMeta {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    min-width: 0;
    max-width: 60%;
    font-size: 12px;
    line-height: 1.5;
    color: var(--muted);
    text-align: right;
    overflow-wrap: anywhere;
  }
  h1 { margin: 0 0 18px; font-size: 26px; line-height: 1.3; letter-spacing: -0.01em; }
  h2 { margin: 24px 0 10px; font-size: 20px; }
  h3 { margin: 20px 0 8px; font-size: 17px; }
  p { margin: 0 0 14px; }
  a {
    color: var(--ink);
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--ink) 35%, transparent);
    text-underline-offset: 2px;
  }
  code {
    background: var(--surface);
    padding: 2px 6px;
    border-radius: 6px;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 0.9em;
  }
  pre {
    background: var(--surface);
    border-radius: 10px;
    padding: 14px 16px;
    overflow-x: auto;
    margin: 14px 0;
  }
  pre code { background: transparent; padding: 0; }
  blockquote {
    margin: 14px 0;
    padding: 10px 14px;
    background: var(--surface);
    border-left: 3px solid var(--line);
    border-radius: 0 8px 8px 0;
  }
  ul, ol { margin: 0 0 14px; padding-left: 22px; }
  li.taskItem { list-style: none; margin-left: -18px; }
  .tableWrap { overflow-x: auto; margin: 14px 0; }
  table { width: 100%; border-collapse: collapse; font-size: 14px; }
  th, td { border: 1px solid var(--line); padding: 8px 10px; text-align: left; }
  th { background: var(--surface); }
  hr { border: 0; border-top: 1px solid var(--line); margin: 20px 0; }
  img { max-width: 100%; border-radius: 8px; }
  .notice {
    background: var(--infoTint);
    color: var(--infoText);
    border-radius: 10px;
    padding: 12px 14px;
    font-size: 14px;
    margin: 14px 0 22px;
  }
  .errorBox {
    background: var(--dangerTint);
    color: var(--danger);
    border-radius: 10px;
    padding: 12px 14px;
    font-size: 14px;
    margin: 14px 0;
  }
  .field { margin-bottom: 18px; }
  .fieldLabel { display: block; font-weight: 600; margin-bottom: 6px; font-size: 15px; }
  .fieldHint { margin: -2px 0 8px; font-size: 13px; line-height: 1.5; color: var(--muted); white-space: pre-wrap; overflow-wrap: anywhere; }
  .required { color: var(--danger); margin-left: 4px; }
  input[type="text"],
  input[type="number"],
  input[type="date"],
  input[type="password"],
  select,
  textarea {
    width: 100%;
    padding: 10px 14px;
    border: 0;
    border-radius: 12px;
    background: var(--fill);
    color: var(--ink);
    caret-color: var(--brand);
    font: inherit;
    transition: background-color 120ms ease;
  }
  input[type="text"]:focus,
  input[type="number"]:focus,
  input[type="date"]:focus,
  input[type="password"]:focus,
  select:focus,
  textarea:focus { outline: none; background: var(--inputFocus); }
  input[type="radio"], input[type="checkbox"] { accent-color: var(--ink); }
  textarea { min-height: 110px; resize: vertical; }
  .optionList { display: flex; flex-direction: column; gap: 8px; }
  .ratingRow { display: flex; flex-wrap: wrap; gap: 10px; }
  .optionItem {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
    border-radius: 8px;
    background: var(--fill);
    cursor: pointer;
  }
  .btn {
    display: inline-block;
    border: 0;
    border-radius: 12px;
    padding: 11px 22px;
    background: var(--ink);
    color: var(--onInk);
    font: inherit;
    font-weight: 600;
    cursor: pointer;
  }
  .btn:hover { background: color-mix(in srgb, var(--ink) 92%, var(--onInk)); }
  .btn:focus-visible { outline: none; background: color-mix(in srgb, var(--ink) 84%, var(--brand)); }
  @media (max-width: 600px) {
    body { padding: 16px 10px 40px; }
    .card { padding: 20px 16px 24px; }
    .surveyCover { width: calc(100% + 32px); margin: -20px -16px 20px; max-height: 220px; }
  }
`;

function renderPageShell(title: string, bodyHtml: string, noindex = false): string {
  const robotsTag = noindex ? '<meta name="robots" content="noindex, nofollow" />' : "";
  return `<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  ${robotsTag}
  <title>${escapeHtml(title)}</title>
  <style>${pageStyles}</style>
</head>
<body>
  <main class="wrap">${bodyHtml}</main>
</body>
</html>`;
}

// 公开页（文档 / 调研）顶栏：左上角 Coda 标志与「Coda for Work」（点击在新页面打开官网），右上角逐行放说明。说明只出现在页面里，
// 浏览器标签标题（<title>）只用文档或调研标题。
function renderPageHead(metaLines: string[] = []): string {
  const metaHtml = metaLines.length
    ? `<div class="pageMeta">${metaLines.map(line => `<span>${escapeHtml(line)}</span>`).join("")}</div>`
    : "";
  return `<header class="pageHead">
      <a class="brandMark" href="https://codabot.app/" target="_blank" rel="noopener noreferrer" title="访问 Coda 官网"><img src="/brand/codaMark.svg" width="28" height="28" alt="" /><span>Coda for Work</span></a>
      ${metaHtml}
    </header>`;
}

function parseCookies(headerValue: string | null): Map<string, string> {
  const map = new Map<string, string>();
  if (!headerValue) return map;
  for (const part of headerValue.split(";")) {
    const idx = part.indexOf("=");
    if (idx <= 0) continue;
    const key = part.slice(0, idx).trim();
    const val = part.slice(idx + 1).trim();
    map.set(key, val);
  }
  return map;
}

function cookieNameForSlug(slug: string): string {
  return `coda_ws_p_${slug.replace(/[^A-Za-z0-9_-]/g, "_")}`;
}

async function verifyDocUnlockCookie(
  request: Request,
  slug: string,
  signingKey: string,
  pwdFingerprint: string,
): Promise<boolean> {
  const cookies = parseCookies(request.headers.get("Cookie"));
  const raw = cookies.get(cookieNameForSlug(slug));
  if (!raw) return false;
  const dot = raw.lastIndexOf(".");
  if (dot <= 0) return false;
  const payload = raw.slice(0, dot);
  const sig = raw.slice(dot + 1);
  const parts = payload.split(":");
  if (parts.length !== 3 || parts[0] !== slug || parts[2] !== pwdFingerprint) return false;
  const exp = Number(parts[1]);
  if (!Number.isFinite(exp) || exp <= Date.now()) return false;
  return hmacVerify(signingKey, payload, sig);
}

async function buildDocUnlockCookieHeader(
  request: Request,
  slug: string,
  signingKey: string,
  pwdFingerprint: string,
): Promise<string> {
  const exp = Date.now() + 24 * 60 * 60 * 1000;
  const payload = `${slug}:${exp}:${pwdFingerprint}`;
  const sig = await hmacSign(signingKey, payload);
  const isHttps = new URL(request.url).protocol === "https:";
  const secureFlag = isHttps ? "; Secure" : "";
  return `${cookieNameForSlug(slug)}=${payload}.${sig}; Path=/p/${encodeURIComponent(slug)}; HttpOnly; SameSite=Lax; Max-Age=86400${secureFlag}`;
}

function renderPasswordGateHtml(title: string, slug: string, errorMessage?: string, noindex = false): string {
  const errHtml = errorMessage ? `<div class="errorBox">${escapeHtml(errorMessage)}</div>` : "";
  return renderPageShell(
    title,
    `<section class="card">
      ${renderPageHead(["公开只读文档", "需要访问密码"])}
      <h1>${escapeHtml(title)}</h1>
      ${errHtml}
      <form method="POST" action="/p/${encodeURIComponent(slug)}">
        <div class="field">
          <label class="fieldLabel" for="docPassword">请输入访问密码</label>
          <input id="docPassword" name="password" type="password" required autocomplete="current-password" />
        </div>
        <button class="btn" type="submit">解锁阅读</button>
      </form>
    </section>`,
    noindex,
  );
}

export async function handlePublicDocPage(request: Request, env: Env, slug: string): Promise<Response> {
  const doc = await env.DB
    .prepare(
      "SELECT id, spaceId, parentId, docType, title, contentMd, publicSlug, publicConfigJson, updatedAt FROM documents WHERE publicSlug = ? AND deletedAt IS NULL LIMIT 1",
    )
    .bind(slug)
    .first<Pick<DocumentRow, "id" | "spaceId" | "parentId" | "docType" | "title" | "contentMd" | "publicSlug" | "publicConfigJson" | "updatedAt">>();

  if (!doc) {
    return htmlResponse(
      renderPageShell("文档不存在", `<section class="card">${renderPageHead()}<h1>文档不存在或已取消公开</h1></section>`, true),
      404,
      { noindex: true },
    );
  }

  const config = safeJsonParse<PublicDocConfig>(doc.publicConfigJson, {});
  const noindex = Boolean(config.noindex);

  if (!config.enabled) {
    return htmlResponse(
      renderPageShell("文档未公开", `<section class="card">${renderPageHead()}<h1>该文档当前未对外公开</h1></section>`, true),
      404,
      { noindex: true },
    );
  }

  if (typeof config.expiresAt === "number" && config.expiresAt > 0 && Date.now() > config.expiresAt) {
    return htmlResponse(
      renderPageShell("分享已过期", `<section class="card">${renderPageHead()}<h1>该公开分享链接已过期</h1></section>`, noindex),
      410,
      { noindex },
    );
  }

  if (config.passwordHash) {
    const meta = await readMetaMap(env.DB);
    const signingKey = meta.get("publicSigningKey")?.trim() || env.ADMIN_SECRET?.trim() || "";
    if (!signingKey) {
      return htmlResponse(
        renderPageShell("服务尚未就绪", `<section class="card">${renderPageHead()}<h1>公开分享签名密钥未配置</h1><p>请联系空间管理员完成初始化后再访问。</p></section>`, true),
        503,
        { noindex: true },
      );
    }
    const pwdFingerprint = config.passwordHash.slice(0, 16);
    const unlocked = await verifyDocUnlockCookie(request, slug, signingKey, pwdFingerprint);

    if (!unlocked && request.method === "POST") {
      const ip = extractClientIp(request);
      const rate = await checkRateLimit(env.DB, `pubDocPwd:${slug}:${ip}`, 15, 60_000);
      if (!rate.allowed) {
        return htmlResponse(renderPasswordGateHtml(doc.title, slug, "尝试次数过多，请稍后再试", noindex), 429, {
          noindex,
        });
      }

      const rawBytes = await readLimitedBytes(request, 16 * 1024);
      const rawText = new TextDecoder().decode(rawBytes);
      let password = "";
      const contentType = request.headers.get("Content-Type") ?? "";
      if (contentType.includes("application/json")) {
        const parsed = safeJsonParse<Record<string, unknown>>(rawText, {});
        password = typeof parsed.password === "string" ? parsed.password : "";
      } else {
        password = new URLSearchParams(rawText).get("password") ?? "";
      }

      const candidateHash = await sha256Hex(`${config.passwordSalt ?? ""}:${password}`);
      if (!constantTimeEqualHex(candidateHash, config.passwordHash)) {
        return htmlResponse(renderPasswordGateHtml(doc.title, slug, "访问密码不正确", noindex), 401, {
          noindex,
        });
      }

      const cookieHeader = await buildDocUnlockCookieHeader(request, slug, signingKey, pwdFingerprint);
      const rendered = renderPublicDocBody(doc);
      return htmlResponse(renderPageShell(doc.title, rendered, noindex), 200, {
        noindex,
        extraHeaders: { "Set-Cookie": cookieHeader },
      });
    }

    if (!unlocked) {
      return htmlResponse(renderPasswordGateHtml(doc.title, slug, undefined, noindex), 200, { noindex });
    }
  }

  if (request.method !== "GET" && request.method !== "POST") {
    return htmlResponse(renderPageShell("Method Not Allowed", `<section class="card">${renderPageHead()}<h1>方法不支持</h1></section>`, noindex), 405, {
      noindex,
    });
  }

  return htmlResponse(renderPageShell(doc.title, renderPublicDocBody(doc), noindex), 200, { noindex });
}

function renderPublicDocBody(doc: { title: string; contentMd: string; updatedAt: number }): string {
  const updatedText = new Date(doc.updatedAt).toISOString().slice(0, 16).replace("T", " ");
  const contentHtml = renderMarkdownToSafeHtml(doc.contentMd);
  return `<article class="card">
    ${renderPageHead(["公开只读文档", `更新于 ${updatedText} UTC`])}
    <h1>${escapeHtml(doc.title)}</h1>
    <div class="docBody">${contentHtml}</div>
  </article>`;
}

function isSurveyOpenNow(survey: SurveyRow, now = Date.now()): { ok: boolean; reason?: string } {
  if (survey.isOpen !== 1) {
    return { ok: false, reason: "该调研当前已关闭" };
  }
  if (survey.startsAt !== null && now < survey.startsAt) {
    return { ok: false, reason: "该调研尚未开始" };
  }
  if (survey.endsAt !== null && now > survey.endsAt) {
    return { ok: false, reason: "该调研已结束" };
  }
  return { ok: true };
}

function renderSurveyFieldHtml(field: SurveyFieldDefinition, r2Enabled: boolean, allowAttachment: boolean): string {
  const fieldType = normalizeSurveyFieldType(field.type);
  if (!fieldType || (fieldType === "attachment" && (!r2Enabled || !allowAttachment))) {
    return "";
  }
  const requiredMark = field.required ? '<span class="required">*</span>' : "";
  const requiredAttr = field.required ? " required" : "";
  const idAttr = `field_${escapeHtml(field.id)}`;
  const nameAttr = `ans_${escapeHtml(field.id)}`;
  const placeholderAttr = field.placeholder ? ` placeholder="${escapeHtml(field.placeholder)}"` : "";
  // 字段说明：渲染在标签下方，并以 aria-describedby 关联到输入控件（选项组关联到分组容器）。
  const description = typeof field.description === "string" ? field.description.trim() : "";
  const descriptionId = `${idAttr}_desc`;
  const describedByAttr = description ? ` aria-describedby="${descriptionId}"` : "";
  const acceptAttr = field.acceptedMimes?.length ? ` accept="${escapeHtml(field.acceptedMimes.join(","))}"` : "";
  const descriptionHtml = description ? `<p class="fieldHint" id="${descriptionId}">${escapeHtml(description)}</p>` : "";

  let control = "";
  switch (fieldType) {
    case "singleText":
      control = `<input id="${idAttr}" name="${nameAttr}" type="text"${requiredAttr}${describedByAttr}${placeholderAttr} />`;
      break;
    case "multiText":
      control = `<textarea id="${idAttr}" name="${nameAttr}"${requiredAttr}${describedByAttr}${placeholderAttr}></textarea>`;
      break;
    case "singleSelect": {
      const options = normalizeSurveyOptions(field.options);
      control = `<div class="optionList" role="radiogroup"${describedByAttr}>${options
        .map(
          opt =>
            `<label class="optionItem"><input type="radio" name="${nameAttr}" value="${escapeHtml(opt.value)}"${requiredAttr} /><span>${escapeHtml(opt.label)}</span></label>`,
        )
        .join("")}</div>`;
      break;
    }
    case "multiSelect": {
      const options = normalizeSurveyOptions(field.options);
      control = `<div class="optionList" role="group"${describedByAttr}>${options
        .map(
          opt =>
            `<label class="optionItem"><input type="checkbox" name="${nameAttr}" value="${escapeHtml(opt.value)}" /><span>${escapeHtml(opt.label)}</span></label>`,
        )
        .join("")}</div>`;
      break;
    }
    case "rating": {
      const min = typeof field.min === "number" ? field.min : 1;
      const max = typeof field.max === "number" ? field.max : 5;
      const buttons: string[] = [];
      for (let v = min; v <= max; v += 1) {
        buttons.push(
          `<label class="optionItem"><input type="radio" name="${nameAttr}" value="${v}"${requiredAttr} /><span>${v}</span></label>`,
        );
      }
      control = `<div class="ratingRow" role="radiogroup"${describedByAttr}>${buttons.join("")}</div>`;
      break;
    }
    case "number": {
      const minAttr = typeof field.min === "number" ? ` min="${field.min}"` : "";
      const maxAttr = typeof field.max === "number" ? ` max="${field.max}"` : "";
      control = `<input id="${idAttr}" name="${nameAttr}" type="number" step="any"${minAttr}${maxAttr}${requiredAttr}${describedByAttr}${placeholderAttr} />`;
      break;
    }
    case "date":
      control = `<input id="${idAttr}" name="${nameAttr}" type="date"${requiredAttr}${describedByAttr} />`;
      break;
    case "contact": {
      const contactType = field.contactKind === "email" ? "email" : field.contactKind === "phone" ? "tel" : "text";
      const contactHint = field.contactKind === "email" ? "邮箱" : field.contactKind === "phone" ? "手机号" : "邮箱或手机号";
      control = `<input id="${idAttr}" name="${nameAttr}" type="${contactType}"${requiredAttr}${describedByAttr} placeholder="${escapeHtml(field.placeholder || contactHint)}" />`;
      break;
    }
    case "attachment":
      control = `<input id="${idAttr}" name="${nameAttr}" type="file"${requiredAttr}${describedByAttr}${acceptAttr} />`;
      break;
  }

  return `<div class="field">
    <label class="fieldLabel" for="${idAttr}">${escapeHtml(field.label)}${requiredMark}</label>
    ${descriptionHtml}
    ${control}
  </div>`;
}

export async function handlePublicSurveyPage(env: Env, slug: string): Promise<Response> {
  const survey = await env.DB.prepare("SELECT * FROM surveys WHERE publicSlug = ? LIMIT 1").bind(slug).first<SurveyRow>();
  if (!survey) {
    return htmlResponse(
      renderPageShell("调研不存在", `<section class="card">${renderPageHead()}<h1>调研表单不存在</h1></section>`, true),
      404,
      { noindex: true },
    );
  }

  const openCheck = isSurveyOpenNow(survey);
  if (!openCheck.ok) {
    return htmlResponse(
      renderPageShell(survey.title, `<section class="card">${renderPageHead()}<h1>${escapeHtml(survey.title)}</h1><p>${escapeHtml(openCheck.reason ?? "调研未开放")}</p></section>`, true),
      403,
      { noindex: true },
    );
  }

  const r2Enabled = isR2Enabled(env);
  const allowAttachment = survey.allowAttachment === 1;
  const schema = safeJsonParse<SurveyFieldDefinition[]>(survey.schemaJson, []);
  const hasFileField =
    r2Enabled && allowAttachment && schema.some(f => normalizeSurveyFieldType(f.type) === "attachment");
  const enctypeAttr = hasFileField ? ' enctype="multipart/form-data"' : "";
  const introHtml = survey.introMd ? `<div class="docBody">${renderMarkdownToSafeHtml(survey.introMd)}</div>` : "";
  const fieldsHtml = schema.map(f => renderSurveyFieldHtml(f, r2Enabled, allowAttachment)).join("");
  const turnstileEnabled = Boolean(survey.turnstileSiteKey && env.TURNSTILE_SECRET_KEY);
  const turnstileBlock = turnstileEnabled
    ? `<div class="field"><div class="cf-turnstile" data-sitekey="${escapeHtml(survey.turnstileSiteKey)}"></div></div>
       <script src="https://challenges.cloudflare.com/turnstile/v0/api.js" async defer></script>`
    : "";

  const limitText = survey.limitPerIp > 0 ? `单 IP 上限 ${survey.limitPerIp} 次` : "单 IP 不限次数";
  // 头图走单独的 /f/:slug/cover，带上版本号让改图后浏览器换新缓存。
  const coverHtml = readSurveyCover(survey.introJson)
    ? `<img class="surveyCover" src="/f/${encodeURIComponent(slug)}/cover?v=${survey.revision}" alt="" />`
    : "";
  const html = renderPageShell(
    survey.title,
    `<section class="card">
      ${coverHtml}
      ${renderPageHead(["匿名调研问卷", limitText])}
      <h1>${escapeHtml(survey.title)}</h1>
      ${introHtml}
      <div class="notice">${escapeHtml(survey.privacyNotice)}</div>
      <form method="POST" action="/f/${encodeURIComponent(slug)}/submit"${enctypeAttr}>
        ${fieldsHtml}
        ${turnstileBlock}
        <button class="btn" type="submit">提交问卷</button>
      </form>
    </section>`,
    true,
  );

  return htmlResponse(html, 200, { allowTurnstile: turnstileEnabled, noindex: true });
}

// 公开调研头图：只在问卷当前可填写时给出，内容类型取自白名单并禁止嗅探；改图会换 ?v= 版本号，所以可以缓存一天。
export async function handlePublicSurveyCover(env: Env, slug: string): Promise<Response> {
  const survey = await env.DB.prepare("SELECT * FROM surveys WHERE publicSlug = ? LIMIT 1").bind(slug).first<SurveyRow>();
  const cover = survey && isSurveyOpenNow(survey).ok ? readSurveyCover(survey.introJson) : null;
  if (!cover) {
    return new Response("Not Found", {
      status: 404,
      headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store", ...baseSecurityHeaders },
    });
  }
  return new Response(decodeCoverBytes(cover), {
    status: 200,
    headers: {
      "Content-Type": cover.mime,
      "Content-Length": String(cover.bytes),
      "Cache-Control": "public, max-age=86400",
      "Content-Security-Policy": "default-src 'none'",
      ...baseSecurityHeaders,
    },
  });
}

function wantsJsonResponse(request: Request): boolean {
  const accept = request.headers.get("Accept") ?? "";
  const contentType = request.headers.get("Content-Type") ?? "";
  return contentType.includes("application/json") || accept.includes("application/json");
}

function isValidContactValue(value: string, kind?: "email" | "phone" | "any"): boolean {
  const trimmed = value.trim();
  const email = /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(trimmed);
  const phone = /^[+\d][\d\s-]{5,20}$/.test(trimmed);
  return kind === "email" ? email : kind === "phone" ? phone : email || phone;
}

// 与 <input accept> 同样的写法：`.pdf` 按扩展名、`image/*` 按大类、其余按完整 MIME 比对。
function fileAccepted(file: File, accepted: string[]): boolean {
  const name = file.name.toLowerCase();
  const mime = file.type.toLowerCase();
  return accepted.some(entry => {
    const rule = entry.trim().toLowerCase();
    if (rule.startsWith(".")) return name.endsWith(rule);
    if (rule.endsWith("/*")) return mime.startsWith(rule.slice(0, -1));
    return rule !== "" && mime === rule;
  });
}

async function surveyStillExists(env: Env, surveyId: string): Promise<boolean> {
  return Boolean(await env.DB.prepare("SELECT 1 AS ok FROM surveys WHERE id = ? LIMIT 1").bind(surveyId).first());
}

async function verifyTurnstile(secretKey: string, token: string, ip: string): Promise<boolean> {
  const form = new URLSearchParams();
  form.set("secret", secretKey);
  form.set("response", token);
  if (ip && ip !== "local-dev" && ip !== "unknown") {
    form.set("remoteip", ip);
  }
  const resp = await fetch("https://challenges.cloudflare.com/turnstile/v0/siteverify", {
    method: "POST",
    body: form,
  });
  if (!resp.ok) return false;
  const data = (await resp.json()) as { success?: boolean };
  return Boolean(data.success);
}

async function ensureIpHashSalt(db: D1Database, meta: Map<string, string>): Promise<string> {
  const existing = meta.get("ipHashSalt")?.trim();
  if (existing) {
    return existing;
  }
  const randomBytes = new Uint8Array(24);
  crypto.getRandomValues(randomBytes);
  const candidate = `salt_${bytesToHex(randomBytes)}`;
  await db
    .prepare("INSERT OR IGNORE INTO meta (key, value) VALUES ('ipHashSalt', ?)")
    .bind(candidate)
    .run();
  const persisted = await db
    .prepare("SELECT value FROM meta WHERE key = 'ipHashSalt' LIMIT 1")
    .first<{ value: string }>();
  const value = persisted?.value?.trim();
  if (!value) {
    throw new ApiError(500, "无法初始化调研防刷盐值");
  }
  meta.set("ipHashSalt", value);
  return value;
}

export async function handlePublicSurveySubmit(request: Request, env: Env, slug: string): Promise<Response> {
  const asJson = wantsJsonResponse(request);
  const respondFailure = (status: number, message: string): Response => {
    if (asJson) {
      return jsonError(status, message);
    }
    return htmlResponse(
      renderPageShell("提交失败", `<section class="card">${renderPageHead()}<h1>无法提交</h1><div class="errorBox">${escapeHtml(message)}</div></section>`, true),
      status,
      { noindex: true },
    );
  };
  const uploadedAttachments: { id: string; storageKey: string }[] = [];

  try {
    const survey = await env.DB.prepare("SELECT * FROM surveys WHERE publicSlug = ? LIMIT 1").bind(slug).first<SurveyRow>();
    if (!survey) {
      return respondFailure(404, "调研表单不存在");
    }

    const openCheck = isSurveyOpenNow(survey);
    if (!openCheck.ok) {
      return respondFailure(403, openCheck.reason ?? "调研未开放");
    }

    const ip = extractClientIp(request);
    const now = Date.now();
    const rate = await checkRateLimit(env.DB, `surveySubmit:${survey.id}:${ip}`, 10, 60_000, now);
    if (!rate.allowed) {
      return respondFailure(429, "提交过于频繁，请稍后再试");
    }

    const meta = await readMetaMap(env.DB);
    const ipHashSalt = await ensureIpHashSalt(env.DB, meta);
    const submitterIpHash = await hashIp(ip, `${survey.id}:${ipHashSalt}`);

    if (survey.limitPerIp > 0) {
      const countRow = await env.DB
        .prepare("SELECT COUNT(*) AS cnt FROM surveyResponses WHERE surveyId = ? AND submitterIpHash = ? AND isInvalid = 0")
        .bind(survey.id, submitterIpHash)
        .first<{ cnt: number }>();
      if ((countRow?.cnt ?? 0) >= survey.limitPerIp) {
        return respondFailure(429, "当前 IP 已达到此问卷的最大提交次数限制");
      }
    }

    const contentType = request.headers.get("Content-Type") ?? "";
    const r2Enabled = isR2Enabled(env);
    const allowAttachment = r2Enabled && survey.allowAttachment === 1;
    const rawAnswers: Record<string, unknown> = {};
    const uploadedFiles = new Map<string, File>();
    let turnstileToken = "";

    if (contentType.includes("multipart/form-data")) {
      const maxTotalBytes = maxPublicSubmitBytes + (allowAttachment ? survey.maxFileBytes + 16 * 1024 : 0);
      const declaredLen = Number(request.headers.get("Content-Length") ?? 0);
      if (Number.isFinite(declaredLen) && declaredLen > maxTotalBytes) {
        return respondFailure(413, "请求体大小超过限制");
      }
      const formData = await request.formData();
      let textBytes = 0;
      const encoder = new TextEncoder();
      formData.forEach((value, key) => {
        if (typeof value === "string") {
          textBytes += encoder.encode(value).byteLength + encoder.encode(key).byteLength;
          if (key === "cf-turnstile-response" || key === "turnstileToken") {
            turnstileToken = value;
            return;
          }
          const fieldKey = key.startsWith("ans_") ? key.slice(4) : key;
          const prev = rawAnswers[fieldKey];
          if (prev === undefined) {
            rawAnswers[fieldKey] = value;
          } else if (Array.isArray(prev)) {
            prev.push(value);
          } else {
            rawAnswers[fieldKey] = [prev, value];
          }
        } else {
          const fieldKey = key.startsWith("ans_") ? key.slice(4) : key;
          uploadedFiles.set(fieldKey, value);
        }
      });
      if (textBytes > maxPublicSubmitBytes) {
        return respondFailure(413, "文本表单内容超过 128 KiB 上限");
      }
    } else if (contentType.includes("application/x-www-form-urlencoded")) {
      const bytes = await readLimitedBytes(request, maxPublicSubmitBytes);
      const params = new URLSearchParams(new TextDecoder().decode(bytes));
      for (const [key, value] of params.entries()) {
        if (key === "cf-turnstile-response" || key === "turnstileToken") {
          turnstileToken = value;
          continue;
        }
        const fieldKey = key.startsWith("ans_") ? key.slice(4) : key;
        const prev = rawAnswers[fieldKey];
        if (prev === undefined) {
          rawAnswers[fieldKey] = value;
        } else if (Array.isArray(prev)) {
          prev.push(value);
        } else {
          rawAnswers[fieldKey] = [prev, value];
        }
      }
    } else {
      const bytes = await readLimitedBytes(request, maxPublicSubmitBytes);
      const rawText = new TextDecoder().decode(bytes).trim();
      if (!rawText) {
        return respondFailure(400, "请求体不能为空");
      }
      let parsed: unknown;
      try {
        parsed = JSON.parse(rawText);
      } catch {
        return respondFailure(400, "请求体不是有效 JSON");
      }
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        return respondFailure(400, "请求体必须是 JSON 对象");
      }
      const record = parsed as Record<string, unknown>;
      if (typeof record.turnstileToken === "string") {
        turnstileToken = record.turnstileToken;
      } else if (typeof record["cf-turnstile-response"] === "string") {
        turnstileToken = record["cf-turnstile-response"];
      }
      const answersSource =
        record.answers && typeof record.answers === "object" && !Array.isArray(record.answers)
          ? (record.answers as Record<string, unknown>)
          : record;
      for (const [key, val] of Object.entries(answersSource)) {
        if (key === "turnstileToken" || key === "cf-turnstile-response") continue;
        rawAnswers[key] = val;
      }
    }

    if (survey.turnstileSiteKey && env.TURNSTILE_SECRET_KEY) {
      if (!turnstileToken) {
        return respondFailure(400, "请先完成人机验证");
      }
      const ok = await verifyTurnstile(env.TURNSTILE_SECRET_KEY, turnstileToken, ip);
      if (!ok) {
        return respondFailure(403, "人机验证未通过，请重试");
      }
    }

    const schema = safeJsonParse<SurveyFieldDefinition[]>(survey.schemaJson, []);
    const responseId = newId("sres");
    const validatedAnswers: Record<string, unknown> = {};
    const pendingAttachments: { fieldId: string; file: File }[] = [];

    for (const field of schema) {
      const fieldType = normalizeSurveyFieldType(field.type);
      if (!fieldType) {
        continue;
      }
      if (fieldType === "attachment") {
        const file = uploadedFiles.get(field.id);
        if (!file || file.size === 0) {
          if (field.required && allowAttachment) {
            return respondFailure(400, `请上传必填附件: ${field.label}`);
          }
          continue;
        }
        if (!allowAttachment) {
          return respondFailure(400, "当前调研未开启附件上传");
        }
        // 字段级大小与类型限制（表单上的 accept 只是提示，直接提交可以绕过）；全局上限由 uploadAttachment 再核一次。
        if (typeof field.maxFileBytes === "number" && file.size > field.maxFileBytes) {
          return respondFailure(400, `附件超过大小限制: ${field.label}`);
        }
        if (field.acceptedMimes?.length && !fileAccepted(file, field.acceptedMimes)) {
          return respondFailure(400, `附件类型不符合要求: ${field.label}`);
        }
        pendingAttachments.push({ fieldId: field.id, file });
        continue;
      }

      const rawVal = rawAnswers[field.id];
      const isEmpty =
        rawVal === undefined ||
        rawVal === null ||
        (typeof rawVal === "string" && rawVal.trim() === "") ||
        (Array.isArray(rawVal) && rawVal.length === 0);

      if (isEmpty) {
        if (field.required) {
          return respondFailure(400, `请填写必填项: ${field.label}`);
        }
        continue;
      }

      switch (fieldType) {
        case "singleText":
        case "multiText": {
          const text = String(rawVal).trim();
          if (text.length > 10_000) {
            return respondFailure(400, `字段内容过长: ${field.label}`);
          }
          validatedAnswers[field.id] = text;
          break;
        }
        case "singleSelect": {
          const choice = String(rawVal);
          const allowedValues = normalizeSurveyOptions(field.options).map(opt => opt.value);
          if (allowedValues.length > 0 && !allowedValues.includes(choice)) {
            return respondFailure(400, `无效选项: ${field.label}`);
          }
          validatedAnswers[field.id] = choice;
          break;
        }
        case "multiSelect": {
          const list = Array.isArray(rawVal) ? rawVal.map(v => String(v)) : [String(rawVal)];
          const allowedValues = normalizeSurveyOptions(field.options).map(opt => opt.value);
          if (allowedValues.length > 0) {
            for (const item of list) {
              if (!allowedValues.includes(item)) {
                return respondFailure(400, `无效多选项: ${field.label}`);
              }
            }
          }
          validatedAnswers[field.id] = list;
          break;
        }
        case "rating":
        case "number": {
          const num = Number(rawVal);
          if (!Number.isFinite(num)) {
            return respondFailure(400, `请输入有效数字: ${field.label}`);
          }
          if (typeof field.min === "number" && num < field.min) {
            return respondFailure(400, `${field.label} 不能小于 ${field.min}`);
          }
          if (typeof field.max === "number" && num > field.max) {
            return respondFailure(400, `${field.label} 不能大于 ${field.max}`);
          }
          validatedAnswers[field.id] = num;
          break;
        }
        case "date": {
          const dateText = String(rawVal).trim();
          if (!/^\d{4}-\d{2}-\d{2}$/.test(dateText)) {
            return respondFailure(400, `日期格式无效: ${field.label}`);
          }
          validatedAnswers[field.id] = dateText;
          break;
        }
        case "contact": {
          const contactText = String(rawVal).trim();
          if (!isValidContactValue(contactText, field.contactKind)) {
            return respondFailure(400, `联系方式格式无效: ${field.label}`);
          }
          validatedAnswers[field.id] = contactText;
          break;
        }
      }
    }

    for (const item of pendingAttachments) {
      const att = await uploadAttachment(env.DB, env, {
        spaceId: survey.spaceId,
        ownerType: "surveyResponse",
        ownerId: responseId,
        file: item.file,
        maxBytes: survey.maxFileBytes,
        createdBy: "anonymous",
      });
      uploadedAttachments.push({ id: att.id, storageKey: att.storageKey });
      validatedAnswers[item.fieldId] = { attachmentId: att.id, fileName: att.fileName, sizeBytes: att.sizeBytes };
    }

    const country = request.headers.get("CF-IPCountry")?.trim().slice(0, 16) ?? "";
    const userAgent = (request.headers.get("User-Agent") ?? "").slice(0, 300);

    if (survey.limitPerIp > 0) {
      const insertRes = await env.DB
        .prepare(
          `INSERT INTO surveyResponses (
            id, surveyId, answersJson, isInvalid, submitterIp, submitterIpHash,
            submitterCountry, userAgent, submittedAt
          )
          SELECT ?, ?, ?, 0, ?, ?, ?, ?, ?
          WHERE EXISTS (SELECT 1 FROM surveys WHERE id = ?)
          AND (
            SELECT COUNT(*) FROM surveyResponses
            WHERE surveyId = ? AND submitterIpHash = ? AND isInvalid = 0
          ) < ?`,
        )
        .bind(
          responseId,
          survey.id,
          JSON.stringify(validatedAnswers),
          ip,
          submitterIpHash,
          country,
          userAgent,
          now,
          survey.id,
          survey.id,
          submitterIpHash,
          survey.limitPerIp,
        )
        .run();
      if ((insertRes.meta?.changes ?? 0) === 0) {
        await deleteAttachments(env.DB, env, uploadedAttachments);
        if (!(await surveyStillExists(env, survey.id))) return respondFailure(404, "调研表单不存在");
        return respondFailure(429, "当前 IP 已达到此问卷的最大提交次数限制");
      }
    } else {
      // 只在调研仍在时写入：提交途中调研被删除时，不留下带原始 IP 的孤儿回复。
      const insertRes = await env.DB
        .prepare(
          `INSERT INTO surveyResponses (
            id, surveyId, answersJson, isInvalid, submitterIp, submitterIpHash,
            submitterCountry, userAgent, submittedAt
          )
          SELECT ?, ?, ?, 0, ?, ?, ?, ?, ?
          WHERE EXISTS (SELECT 1 FROM surveys WHERE id = ?)`,
        )
        .bind(
          responseId,
          survey.id,
          JSON.stringify(validatedAnswers),
          ip,
          submitterIpHash,
          country,
          userAgent,
          now,
          survey.id,
        )
        .run();
      if ((insertRes.meta?.changes ?? 0) === 0) {
        await deleteAttachments(env.DB, env, uploadedAttachments);
        return respondFailure(404, "调研表单不存在");
      }
    }

    if (asJson) {
      return jsonOk({ responseId, surveyId: survey.id, submittedAt: now }, 201);
    }

    return htmlResponse(
      renderPageShell(
        "提交成功",
        `<section class="card">
          ${renderPageHead(["匿名调研问卷", "已接收"])}
          <h1>感谢参与调研</h1>
          <p>您对「${escapeHtml(survey.title)}」的回复已成功记录，可以关闭本页面。</p>
        </section>`,
        true,
      ),
      201,
      { noindex: true },
    );
  } catch (err) {
    await deleteAttachments(env.DB, env, uploadedAttachments);
    if (err instanceof ApiError) {
      return respondFailure(err.status, err.message);
    }
    throw err;
  }
}
