# 传输验证

## 桌面原型

在两端安装 [Sendme 0.37.2](https://github.com/n0-computer/sendme/releases/tag/v0.37.2) 和 `b3sum`。先禁用 Sendme 中继，用包含局域网地址的票据测基线，再用同一网络和文件测试同一提交的 Trand。先在给定方向使用同一份 4 KiB 和 1 GiB（1,073,741,824 字节）文件跑两款工具。之后对调发送端与接收端。每次都用 `b3sum` 核对源和收件的 BLAKE3。

| 场景 | 操作 | 验收 |
| --- | --- | --- |
| 同一局域网 | 两端关闭 TUN，两个方向各做三轮 | 收件大小和哈希与源文件一致，Trand 实际路径为直连 |
| 局域网无互联网 | 断开互联网出口并保留局域网，两个方向各做一轮 | Trand 双向收发成功，哈希一致 |
| Clash TUN | Windows 单开、Mac 单开、两端都开，每种状态双向各一轮 | 记录路径和失败阶段，成功收件的哈希一致 |
| 传输中断 | 大文件传输中切断连接，再恢复网络 | 未完整的文件不会被报告为成功。实现续传后，重试应复用已验证的数据，且最终哈希一致 |

先记录两端原有 Clash TUN 和联网状态，联测结束后恢复。断网前先验证外网可达；断开网络上联后检查两台机器还能在局域网相互连接、且均无法访问外网。物理断开或配置网络时，在设备本地保留可恢复的操作入口。

## Windows 命令

从仓库根目录运行。PowerShell 脚本从 `target/bench/tools` 或 `PATH` 找 Sendme 和 `b3sum`。

```powershell
cargo build --release --workspace --locked
.\scripts\bench-windows.ps1 -Tool sendme -Role loopback -Runs 3
.\scripts\bench-windows.ps1 -Tool trand -Role loopback -Runs 3
.\scripts\bench-windows.ps1 -Tool trand -Role loopback -Interrupt
```

回环命令会在 `target/bench/input` 生成可复用的测试文件。以下使用示例本机 IPv4，请换成实际的局域网地址。跨机时两条命令只运行与本机角色对应的一条。

```powershell
$lanIp = '192.168.1.20'
.\scripts\bench-windows.ps1 -Tool sendme -Role send -BindAddress $lanIp -File .\target\bench\input\random-1073741824.bin -Network online -Tun off
New-Item -ItemType Directory -Path .\target\bench\receive-trial
$sourceHash = Read-Host '输入发送端公布的 BLAKE3'
.\scripts\bench-windows.ps1 -Tool sendme -Role receive -BindAddress $lanIp -File .\target\bench\receive-trial\random-1073741824.bin -ExpectedBlake3 $sourceHash -Network online -Tun off
```

把 `sendme` 改为 `trand` 即可使用相同的角色命令。每个接收轮次使用新的目录。Sendme 根据源文件名创建收件，接收参数中的文件名应与发送端一致。接收端通过遮蔽输入粘贴票据。`-TicketFromStdin` 便于在自动测试中通过标准输入交接票据。`peer.csv` 记录本机角色和结果，票据值只在终端交接。`bench-offline.ps1` 的输出仍属于回环验证。

## Mac mini 命令

替换示例 IP，并准备每轮的源文件或独立收件目录。两条命令分别对应 Mac 的发送和接收角色。

```bash
cargo build --release --workspace --locked
TUN=off NETWORK=online bash scripts/bench-macos.sh sendme send ./random-1073741824.bin 192.168.1.21
mkdir -p ./target/bench/receive-trial
TUN=off NETWORK=online bash scripts/bench-macos.sh sendme receive ./target/bench/receive-trial/random-1073741824.bin 192.168.1.21
```

先比对打印的源和收件哈希，再停止 Sendme 发送进程。换用 `trand` 重跑两个方向。Windows 的测试记录位于 `target/bench`，Mac 用终端输出的 `time -l` 记录端到端时间和最大驻留内存。

如通过 Sendme 移交候选版本，在 Windows 运行 `git bundle create target/bench/trand-lan.bundle codex/lan-transfer-cli`。Mac 接收后运行 `git clone --branch codex/lan-transfer-cli ./trand-lan.bundle trand`，双方用 `git rev-parse HEAD` 核对提交再构建。

## 结果口径

- 每轮保存两端工具版本、设备方向、文件大小、网络和 TUN 状态、BLAKE3 结果、峰值内存和连接路径。Windows 用峰值工作集，macOS 用最大驻留内存。跨平台的内存数字标注各自的测量项。
- 端到端吞吐以文件字节数除以接收进程总用时。Trand 同时报告局域网端点绑定、QUIC 握手、文件 I/O、保存、确认和关闭的耗时。Sendme 缺少分段值时保留端到端数据。路径根据工具输出记录为直连、中继或未知。
- 记录回环和跨机结果时明确写出拓扑。跨机失败要记录失败阶段。测试文件、票据、原始会话记录和局域网地址保存在本机。

## Windows 单机实测

2026-12-10 在 Windows 上通过 `127.0.0.1` 测量。两款工具均使用发布构建，采用同一份 1 GiB 源文件，每款三轮。外网保持连接，TUN 状态未作为本次条件控制。吞吐和峰值工作集取三轮中位数。

| 工具 | 端到端吞吐（MiB/s） | 发送端峰值工作集（MiB） | 接收端峰值工作集（MiB） | BLAKE3 | 路径 |
| --- | ---: | ---: | ---: | --- | --- |
| Sendme 0.37.2 | 103.9 | 21.8 | 23.6 | 3/3 | 未知，已禁用中继 |
| Trand 0.1.0 | 128.9 | 20.8 | 20.1 | 3/3 | 直连 |

Trand 五轮 4 KiB 收件用时为 106–128 ms，其中启动约 0.7–0.8 ms，绑定约 28–48 ms，握手约 4–6 ms，落盘约 2–9 ms，确认约 26–39 ms，端点关闭均低于 1 ms。早期约 4.3 秒的进程退出延迟在这五轮未复现。收件约 19 MiB 时中止发送进程，收件方退出码为 1，未创建最终文件，临时文件残留为 0。两个工具的跨机脚本入口也通过同一台 Windows 的 WLAN IPv4 完成了 4 KiB 票据和独立哈希检查。真实 Windows ↔ Mac mini、断网及 Clash TUN 矩阵待测。

## Android 与跨网络

- Android 接入后，在真机上测试 Android ↔ Windows 和 Android ↔ macOS。每对设备双向传输两种大小的文件，覆盖系统文件选择和收件保存，核对哈希。
- 中继接入后，用两个独立网络测试跨网直连，再在可控环境中让直连不可达以验证中继回退。记录实际路径、连接耗时和吞吐，核对最终文件哈希。
