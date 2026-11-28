import { isWorkspaceLeaseAuthorityExpected, requireWorkspaceLeaseAuthority } from "./leaseAuthority";

// 单端占用：同一工程同一时刻只在一个客户端（本机桌面、线上 Web 接力或设备互联）中打开编辑。
// 认领、续期与释放（/api/workspaces/lease/*）已由桌面外壳的原生路由持有，唯一权威是 Rust `coda_core::lease`；
// 这里只剩写入前的校验。没有 Rust 权威的运行环境（手机本机服务）不再持有占用记录，写入一律放行。

// 调用方须在持有目标文件锁后调用：校验通过的旧写入与接管方的保存互斥，接管方保存的内容不会被它盖掉。
// ACT: 领取占用不等工程内写入结束，Agent 运行期间一直持有会话文件锁，等待会让打开和接管都失败；上限是接管瞬间在途的旧写入仍会落盘。
// 只拒绝他端持有占用或本端已失去占用的写入：没有占用记录的目录（新建工程、打开前补写清单、Coda、服务器工作区选择器）照常写入；
// 过期但没人领取的占用仍归原客户端，电脑休眠唤醒后不被踢出。
export async function assertLease(directory: string, clientId: string | undefined) {
  if (isWorkspaceLeaseAuthorityExpected()) await requireWorkspaceLeaseAuthority().assert(directory, clientId);
}
