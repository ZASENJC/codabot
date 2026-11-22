import { apiRequest } from "./api.js";

const detachedStatuses = new Set([502, 503, 504]);

async function readErrorMessage(res) {
  const text = await res.text().catch(() => "");
  if (text) {
    try {
      const parsed = JSON.parse(text);
      if (parsed && typeof parsed.message === "string" && parsed.message) {
        return parsed.message;
      }
    } catch {
      return text.slice(0, 200);
    }
  }
  if (detachedStatuses.has(res.status)) {
    return "电脑暂时离线或连接中断";
  }
  return `请求失败（${res.status}）`;
}

export async function streamBotTurn({ payload, signal, onEvent }) {
  let res;
  try {
    res = await fetch("/api/bot", {
      method: "POST",
      credentials: "same-origin",
      headers: {
        "x-coda-workspace": "1",
        "Content-Type": "application/json",
        Accept: "application/x-ndjson, application/json",
      },
      body: JSON.stringify(payload),
      signal,
    });
  } catch (err) {
    if (signal && signal.aborted) {
      return { outcome: "aborted", receivedReceipt: false };
    }
    return {
      outcome: "detached",
      receivedReceipt: false,
      status: 0,
      message: (err && err.message) || "网络连接已中断",
    };
  }

  if (!res.ok) {
    const message = await readErrorMessage(res);
    if (detachedStatuses.has(res.status)) {
      return { outcome: "detached", receivedReceipt: false, status: res.status, message };
    }
    return { outcome: "error", receivedReceipt: false, status: res.status, message };
  }

  let receivedReceipt = false;
  let receivedDone = false;

  const processLine = (rawLine) => {
    const line = rawLine.trim();
    if (!line) return;
    let evt;
    try {
      evt = JSON.parse(line);
    } catch {
      return;
    }
    if (!evt || typeof evt !== "object") return;
    if (evt.type === "userMessage" || evt.type === "accepted") {
      receivedReceipt = true;
    }
    if (evt.type === "done") {
      receivedDone = true;
    }
    if (typeof onEvent === "function") {
      onEvent(evt);
    }
  };

  if (res.body && typeof res.body.getReader === "function") {
    const reader = res.body.getReader();
    const decoder = new TextDecoder("utf-8");
    let buffer = "";
    try {
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        let newlineIdx = buffer.indexOf("\n");
        while (newlineIdx !== -1) {
          processLine(buffer.slice(0, newlineIdx));
          buffer = buffer.slice(newlineIdx + 1);
          newlineIdx = buffer.indexOf("\n");
        }
      }
      buffer += decoder.decode();
      if (buffer) {
        processLine(buffer);
      }
    } catch (err) {
      if (signal && signal.aborted) {
        return { outcome: "aborted", receivedReceipt };
      }
      if (!receivedDone) {
        return {
          outcome: "detached",
          receivedReceipt,
          message: (err && err.message) || "连接已断开",
        };
      }
    } finally {
      reader.releaseLock();
    }
  } else {
    try {
      const text = await res.text();
      for (const line of text.split("\n")) {
        processLine(line);
      }
    } catch (err) {
      if (signal && signal.aborted) {
        return { outcome: "aborted", receivedReceipt };
      }
      if (!receivedDone) {
        return {
          outcome: "detached",
          receivedReceipt,
          message: (err && err.message) || "连接已断开",
        };
      }
    }
  }

  if (receivedDone) {
    return { outcome: "done", receivedReceipt };
  }
  if (signal && signal.aborted) {
    return { outcome: "aborted", receivedReceipt };
  }
  return { outcome: "detached", receivedReceipt };
}

export function stopBotTurn(sessionFile) {
  return apiRequest("/api/bot", {
    method: "POST",
    json: { sessionFile, stop: true },
  });
}
