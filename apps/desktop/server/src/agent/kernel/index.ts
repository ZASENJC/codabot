// 当前桌面宿主的实现绑定。业务调用使用宿主接口，会话文件由同一适配器持有。
export { createHostSession } from "./pi/session";
export { createHistory, openHistory, memoryHistory } from "./history";
