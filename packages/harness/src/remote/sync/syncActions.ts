import { ref } from "vue";
import { useHost } from "../../host";
import { syncErrorText } from "./syncApi";

// 面板按钮共用的「执行并提示失败」封装：同一时刻只跑一个动作，`busy` 为当前动作的标识。
export function useSyncAction() {
  const { toast } = useHost();
  const busy = ref("");

  async function run<T>(key: string, task: () => Promise<T>, failure: string): Promise<T | undefined> {
    if (busy.value) return undefined;
    busy.value = key;
    try {
      return await task();
    } catch (error) {
      toast.error(syncErrorText(error, failure));
      return undefined;
    } finally {
      busy.value = "";
    }
  }

  return { busy, run };
}
