export interface DiffLine {
  kind: "same" | "add" | "del";
  oldLine?: number;
  newLine?: number;
  text: string;
}

/**
 * 基于行级 LCS 计算前后两份文本的差异行列表。
 */
export function computeLineDiff(beforeText: string, afterText: string): DiffLine[] {
  const a = beforeText.replaceAll("\r\n", "\n").split("\n");
  const b = afterText.replaceAll("\r\n", "\n").split("\n");
  const m = a.length;
  const n = b.length;

  // 对超大文本退化为简化首尾对比，防止 O(M*N) 内存过高。
  if (m * n > 250_000) {
    const out: DiffLine[] = [];
    const maxLen = Math.max(m, n);
    for (let i = 0; i < maxLen; i++) {
      const left = a[i];
      const right = b[i];
      if (left === right && left !== undefined) {
        out.push({ kind: "same", oldLine: i + 1, newLine: i + 1, text: left });
      } else {
        if (left !== undefined) out.push({ kind: "del", oldLine: i + 1, text: left });
        if (right !== undefined) out.push({ kind: "add", newLine: i + 1, text: right });
      }
    }
    return out;
  }

  const dp = Array.from({ length: m + 1 }, () => new Uint32Array(n + 1));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i]![j] = a[i] === b[j] ? dp[i + 1]![j + 1]! + 1 : Math.max(dp[i + 1]![j]!, dp[i]![j + 1]!);
    }
  }

  const result: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (a[i] === b[j]) {
      result.push({ kind: "same", oldLine: i + 1, newLine: j + 1, text: a[i]! });
      i++;
      j++;
    } else if (dp[i + 1]![j]! >= dp[i]![j + 1]!) {
      result.push({ kind: "del", oldLine: i + 1, text: a[i]! });
      i++;
    } else {
      result.push({ kind: "add", newLine: j + 1, text: b[j]! });
      j++;
    }
  }
  while (i < m) {
    result.push({ kind: "del", oldLine: i + 1, text: a[i]! });
    i++;
  }
  while (j < n) {
    result.push({ kind: "add", newLine: j + 1, text: b[j]! });
    j++;
  }
  return result;
}
