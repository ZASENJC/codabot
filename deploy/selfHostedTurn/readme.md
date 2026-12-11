# 自建远程桌面 TURN 中转服务器（coturn）

本模板用于在个人公网云服务器（如腾讯云 CVM / 轻量应用服务器，已安装 Docker）上部署标准 TURN（`use-auth-secret` 模式），为账号下各台被控端提供跨网直连失败时的加密中转通道。

- 媒体流量保持 WebRTC DTLS-SRTP 端到端加密，服务器只转发密文。
- 服务器上不安装 Coda、不登录账号；共享密钥仅保存在本机 `turnserver.conf`（属主 root、权限 `640`，只有容器内 coturn 运行用户所在组可读）与被控端系统钥匙串中。

## 第一步：放行安全组与系统防火墙入站端口

| 协议 | 端口 | 用途 |
| --- | --- | --- |
| UDP | `3478` | STUN / TURN 主通道 |
| TCP | `3478` | 查看端网络封锁 UDP 时的中转备用 |
| UDP | `49160–49200` | 中转端口段（需整体放行） |
| TCP | `5349` | 可选：TURN over TLS（仅绑定域名证书时需要） |

如果系统启用了 `ufw` 或 `firewalld`，除云控制台安全组外也需放行上述端口。

## 第二步：运行一键部署脚本

把本目录（`compose.yaml`、`turnserverTemplate.conf`、`setup.sh`）放到服务器同一目录，用 root 执行（非 root 会直接退出）：

```bash
sudo bash setup.sh
```

若云服务器不在支持元数据自动识别的环境，显式传入公网 IP（示例使用文档保留地址）：

```bash
sudo bash setup.sh --public-ip 203.0.113.10
```

脚本会完成：

1. 生成 32 字节（64 位十六进制）随机共享密钥。
2. 生成启用 `external-ip=<公网IP>/<内网IP>` 与内网/云元数据防护规则（含 `169.254.0.0/16`）的 `turnserver.conf`：只在内网 IP 上监听与分配中转端口（`listening-ip` / `relay-ip`），未传 `--tls-domain` 时关闭 TLS 与 DTLS 监听（`no-tls` / `no-dtls`）。
3. 把 `turnserver.conf` 设为属主 root、属组 `65534`（容器内 coturn 运行用户 nobody 的组）、权限 `640`；设置失败即中止，不放宽为所有用户可读。若传入 `--tls-domain`、`--cert` 与 `--pkey`，脚本会把证书与私钥复制到同目录 `tls/`（同样 `640` 权限归属 `0:65534`）并生成 `compose.override.yaml` 只读挂载进容器。
4. 通过 Docker Compose 拉起或重建（`--force-recreate`）官方 `coturn/coturn:4.6`（`network_mode: host`，日志输出到标准输出，用 `docker compose logs` 查看），确保重跑更换密钥或配置后立即生效。
5. 在终端打印一行 `coda-turn://...` 连接串。

## 第三步：粘贴到被控端并测试

1. 打开待被远控的 Coda Windows 桌面端 → **设置 → 设备互联 → 远程控制 → 自建服务器**。
2. 粘贴上一步终端输出的 `coda-turn://...` 连接串并保存（保存后连接串原文不落盘，密钥只存系统钥匙串）。
3. 点击 **测试**，分别检查 UDP / TCP（以及 TLS，如启用）中转分配是否通过。
   - 若提示「密钥不对（401）」：核对连接串是否完整，或在服务器重新运行 `setup.sh` 后重新粘贴。
   - 若提示「连不上（701/超时）」：检查云控制台安全组与本机防火墙是否放行 `3478` 及 `49160–49200`。
   - 若提示「中转地址是内网 IP」：检查 `turnserver.conf` 中 `external-ip=<公网IP>/<内网IP>` 并重启容器 `docker compose restart`。

## 已知限制

- 只支持单个 IPv4 出网网卡：脚本按默认路由识别内网 IP 并只在该地址上监听与中转；多网卡时用 `--local-ip` 指定，IPv6 不支持。
- 重跑脚本会生成新的共享密钥，各被控端需要重新粘贴连接串。
