// 运维知识库提案确定性敏感凭据预检（Secret Scanner），命中项写入 secretScanFlagsJson 阻断一键直发。

export interface SecretScanFlag {
  line: number;
  rule: string;
  snippet: string;
  severity: "high" | "medium";
}

interface SecretRule {
  name: string;
  severity: "high" | "medium";
  pattern: RegExp;
}

const secretRules: readonly SecretRule[] = [
  {
    name: "pemPrivateKey",
    severity: "high",
    pattern: /-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----/g,
  },
  {
    name: "awsAccessKey",
    severity: "high",
    pattern: /\b(?:AKIA|ASIA|AROA|AIDA)[0-9A-Z]{16}\b/g,
  },
  {
    name: "aliyunAccessKey",
    severity: "high",
    pattern: /\bLTAI[0-9A-Za-z]{12,24}\b/g,
  },
  {
    name: "modelApiKey",
    severity: "high",
    pattern: /\b(?:sk-(?:ant-)?[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{30,})\b/g,
  },
  {
    name: "codaWorkspaceToken",
    severity: "high",
    pattern: /\bcoda_ws_(?:mem|agent|inv)_[A-Za-z0-9_-]{16,}\b/g,
  },
  {
    name: "githubToken",
    severity: "high",
    pattern: /\b(?:(?:ghp|gho|ghu|ghs|ghr)_[0-9A-Za-z]{20,}|github_pat_[0-9A-Za-z_]{20,})\b/g,
  },
  {
    name: "jwtToken",
    severity: "high",
    pattern: /\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b/g,
  },
  {
    name: "passwordUri",
    severity: "high",
    pattern: /\b[a-zA-Z][a-zA-Z0-9+.-]{1,15}:\/\/[^/\s:@]+:[^/\s@]+@[^\s]+/g,
  },
  {
    name: "authHeaderCredential",
    severity: "medium",
    pattern: /\b(?:Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{12,}\b/gi,
  },
];

function maskSnippet(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.length <= 12) return `${trimmed.slice(0, 4)}***`;
  return `${trimmed.slice(0, 6)}***${trimmed.slice(-4)}`;
}

export function scanSecrets(text: string): SecretScanFlag[] {
  if (!text) return [];
  const lines = text.split(/\r?\n/);
  const flags: SecretScanFlag[] = [];
  const seen = new Set<string>();

  for (let idx = 0; idx < lines.length; idx += 1) {
    const lineText = lines[idx] ?? "";
    const lineNumber = idx + 1;
    for (const rule of secretRules) {
      rule.pattern.lastIndex = 0;
      let match: RegExpExecArray | null;
      while ((match = rule.pattern.exec(lineText)) !== null) {
        const snippet = maskSnippet(match[0]);
        const key = `${lineNumber}:${rule.name}:${snippet}`;
        if (!seen.has(key)) {
          seen.add(key);
          flags.push({
            line: lineNumber,
            rule: rule.name,
            snippet,
            severity: rule.severity,
          });
        }
        if (flags.length >= 100) {
          return flags;
        }
      }
    }
  }
  return flags;
}
