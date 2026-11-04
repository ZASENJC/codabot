import axios from "axios";

export type TfRequestOptions = { signal?: AbortSignal };
type TfResponse<T> = { code: number; data: T; message?: string };

const client = axios.create({ baseURL: "https://api.toneagent.app" });

export async function postTf<T>(url: string, body: unknown, fallback = "主站请求失败", { signal }: TfRequestOptions = {}): Promise<T> {
  const { data: response } = await client.post<TfResponse<T>>(url, body, { signal, timeout: 20000 });
  if (!response || typeof response !== "object" || typeof response.code !== "number") throw new Error("主站响应格式不正确");
  if (response.code !== 200) throw new Error(response.message || fallback);
  return response.data;
}
