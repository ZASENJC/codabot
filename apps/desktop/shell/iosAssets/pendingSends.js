const storagePrefix = "codaIosPending:";
const memoryFallback = new Map();

function storageKey(scopeKey) {
  return `${storagePrefix}${String(scopeKey || "default")}`;
}

function readRaw(key) {
  try {
    if (globalThis.sessionStorage) {
      return globalThis.sessionStorage.getItem(key);
    }
  } catch {
    // Fallback to in-memory storage when sessionStorage is unavailable.
  }
  return memoryFallback.has(key) ? memoryFallback.get(key) : null;
}

function writeRaw(key, value) {
  try {
    if (globalThis.sessionStorage) {
      globalThis.sessionStorage.setItem(key, value);
      memoryFallback.delete(key);
      return;
    }
  } catch {
    // Fallback to in-memory storage when sessionStorage is unavailable.
  }
  memoryFallback.set(key, value);
}

function removeRaw(key) {
  try {
    if (globalThis.sessionStorage) {
      globalThis.sessionStorage.removeItem(key);
    }
  } catch {
    // Ignore storage removal error and still clear memory fallback.
  }
  memoryFallback.delete(key);
}

function saveList(scopeKey, list) {
  const key = storageKey(scopeKey);
  if (!Array.isArray(list) || list.length === 0) {
    removeRaw(key);
    return [];
  }
  writeRaw(key, JSON.stringify(list));
  return list;
}

function extractReceiptIds(requestReceipts) {
  const ids = new Set();
  if (!requestReceipts) return ids;
  if (requestReceipts instanceof Set) {
    for (const item of requestReceipts) {
      if (typeof item === "string" && item) ids.add(item);
    }
    return ids;
  }
  if (Array.isArray(requestReceipts)) {
    for (const item of requestReceipts) {
      if (typeof item === "string" && item) {
        ids.add(item);
      } else if (item && typeof item === "object" && typeof item.clientRequestId === "string" && item.clientRequestId) {
        ids.add(item.clientRequestId);
      }
    }
    return ids;
  }
  if (typeof requestReceipts === "object") {
    for (const [key, value] of Object.entries(requestReceipts)) {
      if (key && value) ids.add(key);
    }
  }
  return ids;
}

export function loadPendingSends(scopeKey) {
  const raw = readRaw(storageKey(scopeKey));
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item) => item && typeof item === "object" && typeof item.clientRequestId === "string");
  } catch {
    return [];
  }
}

export function recordPendingSend(scopeKey, entry) {
  if (!entry || typeof entry.clientRequestId !== "string" || !entry.clientRequestId) {
    return loadPendingSends(scopeKey);
  }
  const current = loadPendingSends(scopeKey);
  const nextEntry = {
    ...entry,
    confirmed: Boolean(entry.confirmed),
    createdAt: typeof entry.createdAt === "number" ? entry.createdAt : Date.now(),
  };
  const idx = current.findIndex((item) => item.clientRequestId === entry.clientRequestId);
  if (idx >= 0) {
    current[idx] = { ...current[idx], ...nextEntry };
  } else {
    current.push(nextEntry);
  }
  return saveList(scopeKey, current);
}

export function confirmPendingSend(scopeKey, clientRequestId) {
  if (typeof clientRequestId !== "string" || !clientRequestId) {
    return loadPendingSends(scopeKey);
  }
  const current = loadPendingSends(scopeKey);
  let changed = false;
  const next = current.map((item) => {
    if (item.clientRequestId !== clientRequestId) return item;
    changed = true;
    return { ...item, confirmed: true, confirmedAt: Date.now() };
  });
  return changed ? saveList(scopeKey, next) : current;
}

export function reconcilePendingSends(scopeKey, requestReceipts) {
  const current = loadPendingSends(scopeKey);
  if (current.length === 0) return [];
  const receiptIds = extractReceiptIds(requestReceipts);
  if (receiptIds.size === 0) return current;
  const remaining = current.filter((item) => !receiptIds.has(item.clientRequestId));
  return saveList(scopeKey, remaining);
}

export function removePendingSend(scopeKey, clientRequestId) {
  if (typeof clientRequestId !== "string" || !clientRequestId) {
    return loadPendingSends(scopeKey);
  }
  const current = loadPendingSends(scopeKey);
  const remaining = current.filter((item) => item.clientRequestId !== clientRequestId);
  return saveList(scopeKey, remaining);
}

export function clearPendingSends(scopeKey) {
  removeRaw(storageKey(scopeKey));
}
