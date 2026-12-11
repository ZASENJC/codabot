/**
 * `EXVP` 紧凑视口二进制帧解码器（对应 `crates/codaDocs/src/excel/wireFrame.rs`，`CDE-D7`）。
 *
 * 60 行 × 25 列视口约 10–30 KB，前端 `DataView` 解码耗时 < 0.5 ms。
 */

import type { ExcelDecodedCell, ExcelMergeRange, ExcelViewportFrame } from "../types";

export const exvpFlagHasFormula = 1 << 0;
export const exvpFlagUncalculated = 1 << 1;
export const exvpFlagPossiblyStale = 1 << 2;
export const exvpFlagHasComment = 1 << 3;
export const exvpFlagCircular = 1 << 4;

export const rawValTypeEmpty = 0;
export const rawValTypeNumber = 1;
export const rawValTypeString = 2;
export const rawValTypeBool = 3;
export const rawValTypeError = 4;

const textDecoder = new TextDecoder("utf-8");

export function cellKey(row: number, col: number): string {
  return `${row}:${col}`;
}

export function colIndexToLetters(col: number): string {
  let c = col;
  let out = "";
  while (true) {
    out = String.fromCharCode(65 + (c % 26)) + out;
    if (c < 26) break;
    c = Math.floor(c / 26) - 1;
  }
  return out;
}

export function formatA1(row: number, col: number): string {
  return `${colIndexToLetters(col)}${row + 1}`;
}

export function formatRangeA1(r0: number, c0: number, r1: number, c1: number): string {
  const a0 = Math.min(r0, r1);
  const b0 = Math.min(c0, c1);
  const a1 = Math.max(r0, r1);
  const b1 = Math.max(c0, c1);
  if (a0 === a1 && b0 === b1) return formatA1(a0, b0);
  return `${formatA1(a0, b0)}:${formatA1(a1, b1)}`;
}

export function decodeExvpFrame(buffer: ArrayBuffer): ExcelViewportFrame {
  const view = new DataView(buffer);
  const bytes = new Uint8Array(buffer);
  if (bytes.byteLength < 40) {
    throw new Error("EXVP 视口二进制帧长度不足");
  }
  if (bytes[0] !== 0x45 || bytes[1] !== 0x58 || bytes[2] !== 0x56 || bytes[3] !== 0x50) {
    throw new Error("EXVP 视口二进制帧魔数不匹配");
  }
  const version = view.getUint16(4, true);
  if (version !== 1) {
    throw new Error(`不支持的 EXVP 帧版本：${version}`);
  }

  const rowStart = view.getUint32(8, true);
  const rowEnd = view.getUint32(12, true);
  const colStart = view.getUint32(16, true);
  const colEnd = view.getUint32(20, true);
  const cellCount = view.getUint32(24, true);
  const mergeCount = view.getUint32(28, true);
  const strCount = view.getUint32(32, true);
  const strBlobBytes = view.getUint32(36, true);

  let pos = 40;
  const totalBytes = bytes.byteLength;
  const requireBytes = (needed: number, stage: string) => {
    if (needed < 0 || pos + needed > totalBytes) {
      throw new Error(`EXVP 视口帧截断（${stage}）`);
    }
  };
  if (rowEnd < rowStart || colEnd < colStart) {
    throw new Error("EXVP 视口行列区间非法");
  }
  const numRows = rowEnd - rowStart + 1;
  const numCols = colEnd - colStart + 1;
  if (numRows > 2048 || numCols > 1024 || mergeCount > 100_000 || strCount > 500_000 || cellCount > 500_000) {
    throw new Error("EXVP 视口帧数量超出安全上限");
  }

  requireBytes(numRows * 4, "rowHeights");
  const rowHeights = new Float32Array(numRows);
  for (let i = 0; i < numRows; i += 1) {
    rowHeights[i] = view.getFloat32(pos, true);
    pos += 4;
  }

  requireBytes(numCols * 4, "colWidths");
  const colWidths = new Float32Array(numCols);
  for (let i = 0; i < numCols; i += 1) {
    colWidths[i] = view.getFloat32(pos, true);
    pos += 4;
  }

  requireBytes(mergeCount * 16, "merges");
  const merges: ExcelMergeRange[] = new Array(mergeCount);
  for (let i = 0; i < mergeCount; i += 1) {
    merges[i] = {
      r0: view.getUint32(pos, true),
      c0: view.getUint32(pos + 4, true),
      r1: view.getUint32(pos + 8, true),
      c1: view.getUint32(pos + 12, true),
    };
    pos += 16;
  }

  requireBytes((strCount + 1) * 4, "strOffsets");
  const strOffsets = new Uint32Array(strCount + 1);
  for (let i = 0; i <= strCount; i += 1) {
    strOffsets[i] = view.getUint32(pos, true);
    pos += 4;
  }

  const strBlobStart = pos;
  const padLen = (4 - (strBlobBytes % 4)) % 4;
  requireBytes(strBlobBytes + padLen, "strBlob");
  pos += strBlobBytes + padLen;

  const strings: string[] = new Array(strCount);
  for (let i = 0; i < strCount; i += 1) {
    const s0 = strOffsets[i] ?? 0;
    const s1 = strOffsets[i + 1] ?? s0;
    if (s1 > strBlobBytes || s0 > s1) {
      throw new Error("EXVP 字符串偏移越界");
    }
    if (s1 === s0) {
      strings[i] = "";
    } else {
      strings[i] = textDecoder.decode(bytes.subarray(strBlobStart + s0, strBlobStart + s1));
    }
  }

  requireBytes(cellCount * 16, "cells");
  const cells = new Map<string, ExcelDecodedCell>();
  for (let i = 0; i < cellCount; i += 1) {
    const relRow = view.getUint16(pos, true);
    const relCol = view.getUint16(pos + 2, true);
    const flags = view.getUint8(pos + 4);
    const rawValType = view.getUint8(pos + 5);
    const styleId = view.getUint32(pos + 8, true);
    const displayStrIdx = view.getUint32(pos + 12, true);
    pos += 16;

    const row = rowStart + relRow;
    const col = colStart + relCol;
    cells.set(cellKey(row, col), {
      row,
      col,
      flags,
      rawValType,
      styleId,
      displayText: strings[displayStrIdx] ?? "",
    });
  }

  return {
    rowStart,
    rowEnd,
    colStart,
    colEnd,
    rowHeights,
    colWidths,
    merges,
    cells,
  };
}
