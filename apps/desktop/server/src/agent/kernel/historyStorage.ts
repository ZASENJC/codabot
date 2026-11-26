import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { lstatSync, readFileSync, realpathSync, writeAtomicSync } from "@coda/file";
import type { HostHistoryRow } from "@coda/agent-kernel";
import { codaHistoryVersion, encodeHistoryRows, oldPiHistory } from "./historyRows";
import { convertPiSession } from "./legacyPi/convert";
import { convertProductPiSession } from "./legacyPi/legacy";
import { convertPiEntry } from "./legacyPi/mapping";
import { readCodaSession } from "./sessionFile";

export const historyConflict = () => Object.assign(new Error("会话已被其他写入者修改，请重新打开"), { status: 409, code: "ESTALE" });
export const historyReadonly = (reason: string) => Object.assign(new Error(`会话仅可读取（${reason}）`), { status: 409, code: "HISTORY_READONLY", reason });

export function historyLocation(cwd: string, path: string) {
  const offset = relative(resolve(cwd), resolve(path));
  const parts = offset.split(sep);
  if (isAbsolute(offset) || parts[0] !== ".agent" || parts[1] !== "sessions" || parts.length < 3 || !/^[\w-]+\.jsonl$/.test(basename(path))) {
    throw new Error("无效的会话文件路径");
  }
  // 所有层级都必须属于这个工作区。不能通过 .agent、sessions 或角色子目录的链接改写另一处存档。
  const actual = realpathSync(dirname(path));
  if (relative(join(realpathSync(cwd), ...parts.slice(0, -1)), actual) !== "") throw new Error("会话目录不能经由链接");
  return { directory: parts.slice(0, -1).join("/"), file: parts.at(-1)! };
}

export function readHistoryFile(path: string): Buffer {
  const info = lstatSync(path);
  if (!info.isFile() || info.nlink !== 1) throw new Error("会话必须是未链接的普通文件");
  return readFileSync(path);
}

export function assertHistoryRevision(path: string, expected: Uint8Array): void {
  if (!readHistoryFile(path).equals(expected)) throw historyConflict();
}

export function convertedBytes(bytes: Uint8Array, cwd: string): Uint8Array {
  const version = codaHistoryVersion(bytes);
  try {
    if (version !== undefined && version !== 2) throw new Error("unsupported_session_version");
    const converted = version === 2 ? bytes : convertProductPiSession(bytes);
    if (readCodaSession(converted).header.workspace !== cwd) throw new Error("workspace_mismatch");
    return converted;
  } catch (error) { throw historyReadonly(error instanceof Error ? error.message : "invalid_format"); }
}

function keepOriginal(path: string, source: Buffer): void {
  try { writeAtomicSync(path, source, { exclusive: true }); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
    if (!readHistoryFile(path).equals(source)) throw historyConflict();
  }
}

export function writeUpgradedPi(path: string, source: Uint8Array, output: Uint8Array): void {
  convertPiSession(output);
  assertHistoryRevision(path, source);
  keepOriginal(`${path}.piLegacyOriginal`, Buffer.from(source));
  assertHistoryRevision(path, source);
  writeAtomicSync(path, output);
}

// 调用者持有与运行/删除同一把会话锁。先保存逐字节原件，再发布当前文件；中断重试仅复用完全相同的原件。
export function convertHistoryFile(cwd: string, path: string, expected?: Uint8Array) {
  historyLocation(cwd, path);
  const source = readHistoryFile(path);
  if (expected && !source.equals(expected)) throw historyConflict();
  const output = convertedBytes(source, cwd);
  if (output === source) return { bytes: output, converted: false };
  keepOriginal(`${path}.piOriginal`, source);
  assertHistoryRevision(path, source);
  writeAtomicSync(path, output);
  return { bytes: output, converted: true };
}

export function appendHistoryRow(source: Uint8Array, row: Exclude<HostHistoryRow, { type: "session" }>): Uint8Array {
  // SDK 的可选属性可能是 undefined；先取真实 JSON 形态，再调用严格的存档映射。
  const encoded = JSON.stringify(row);
  const isCoda = codaHistoryVersion(source) === 2;
  const line = isCoda ? JSON.stringify(convertPiEntry(JSON.parse(encoded))) : encoded;
  return Buffer.concat([source, Buffer.from(`${line}\n`)]);
}

// 删除与设置模型一次原子提交；未修改的原生行逐字节保留（包括未知 metadata、其他分支与原生用量）。
export function replaceHistoryRows(path: string, source: Uint8Array, oldRows: HostHistoryRow[], rows: HostHistoryRow[], cwd: string): void {
  convertedBytes(source, cwd);
  if (oldPiHistory(source)) return writeUpgradedPi(path, source, Buffer.from(encodeHistoryRows(rows)));
  const isCoda = codaHistoryVersion(source) === 2;
  let bytes: Uint8Array;
  if (isCoda) {
    const lines = Buffer.from(source).toString("utf8").split("\n");
    const result = rows.map((row, index) => {
      if (row === oldRows[index]) return lines[index]!;
      if (row.type === "session") throw historyConflict();
      return JSON.stringify(convertPiEntry(JSON.parse(JSON.stringify(row))));
    });
    bytes = Buffer.from(`${result.join("\n")}\n`);
    readCodaSession(bytes);
  } else {
    bytes = Buffer.from(encodeHistoryRows(rows));
    convertPiSession(bytes);
  }
  assertHistoryRevision(path, source);
  writeAtomicSync(path, bytes);
}
