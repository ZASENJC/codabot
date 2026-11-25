import { dirname } from "node:path";
import type { HostHistory } from "@coda/agent-kernel";
import { piHistory } from "./pi/history";

export const createHistory = piHistory.create;
export const memoryHistory = piHistory.memory;
export const listHistories = piHistory.list;

export function openHistory(cwd: string, path: string, directory = dirname(path)): HostHistory {
  return piHistory.open(cwd, path, directory);
}
