import { SessionManager } from "@earendil-works/pi-coding-agent";
import type { HostHistory } from "@coda/agent-kernel";
import { piFileView } from "../history";
import { historyTree } from "../historyTree";

// SDK 自行生成 pi 事件、ID 与时间。它的同步提交点写回宿主树，宿主追加后按需刷新 SDK 索引。
export function unwrapHistory(history: HostHistory, cwd: string): SessionManager {
  const path = history.getSessionFile();
  const { original, directory } = piFileView(history);
  const fromSnapshot = () => SessionManager.inMemory(cwd, undefined, history.snapshot());
  let manager = original ? SessionManager.open(original, directory, cwd) : fromSnapshot();
  let tree = historyTree(history), revision = tree.revision;
  function bind() {
    manager.getSessionFile = () => path;
    if (directory) {
      manager.getSessionDir = () => directory;
      manager.isPersisted = () => true;
    }
    manager._persist = entry => { tree.commit(entry); revision = tree.revision; };
  }
  bind();
  // SDK 持有同一个对象直到 dispose。宿主也可在工具或回调中追加、切换分支。
  return new Proxy(manager, { get(_target, key) {
    const current = historyTree(history);
    if (tree !== current || revision !== current.revision) {
      manager = fromSnapshot();
      tree = current;
      revision = tree.revision;
      bind();
    }
    const leaf = history.getLeafId();
    if (leaf !== manager.getLeafId()) {
      if (leaf === null) manager.resetLeaf();
      else manager.branch(leaf);
    }
    if (key === "branch") return (id: string) => { manager.branch(id); history.branch(id); };
    if (key === "resetLeaf") return () => { manager.resetLeaf(); history.resetLeaf(); };
    const value = Reflect.get(manager, key);
    return typeof value === "function" ? value.bind(manager) : value;
  } });
}
