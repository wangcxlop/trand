# 传输验证

## 2026-12-26 桌面待发送列表与拖入文件

本次新增桌面文件入口，复用原有单文件与批量传输，不改变线上的传输格式，也未新增依赖。Windows 使用本次构建的 release 版 `target/release/trand-desktop.exe`，Android 使用手机上已有应用；Mac 未参与本轮操作。

### 已完成

- 用户在 Windows 资源管理器实际拖入文件，确认待发送列表的交互正常。连接前可准备文件，连接后仍须手动发送。自动化观察到列表保留、文件名和大小正确。
- 通过系统文件选择器添加 `target/drag-drop-validation/拖入测试.txt`（41 字节），同样只进入待发送列表。点击“发送文件”后 Windows 显示等待接收，手机才出现同名、同大小的接收请求，并保留拒绝与另存为操作。
- Windows（WLAN，192.168.2.8）与 Android 通过附近设备连接，沿用局域网直连入口；未更改 TUN 或防火墙。用户随后按手动清单完成手机单文件保存、多文件（含零字节文件）接收、1 GiB 文件传输和断开清理，报告测试全部正常。该结果来自用户验收反馈；未提供本轮独立校验结果、耗时和内存数值，不据此给出定量性能结论。
- 新增桌面回归覆盖目录与有效文件混合、无本地路径、重复路径、最多 1024 项、1 GiB 文件只记录路径和大小、文件选择器迟到结果失效、结束会话清空列表且不删除原文件。
- 新增真实 QUIC 回环测试（127.0.0.1 → 127.0.0.1）：准备两个文件时不发请求；对端尚未启用批量扩展时保留待发列表；协商完成后显式发送中文文本与零字节文件，接收端保存，逐字节核对文本和长度，发送端收到保存结果。发送前文件已被删除时保留待发项并报错。测试目录由 tempfile 创建并自动清理，不记录单次票据。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace --locked`、CLI 帮助和版本检查均通过：32 项测试通过，2 项需要特定环境的测试按原设置忽略。

### 样本与后续记录

用户自行操作电脑和手机完成手测。准备的样本位于 `target/drag-drop-validation`，大小和 SHA-256 见该目录的 `expected.json`。1 GiB 样本按块写入，内容为循环 00–FF，SHA-256 为 `2c06ade942ee3f17a048dd1064b2fab046a4bb95386d8bb41b68dc6711ac2af3`。后续如需性能对比，应补充实际耗时、吞吐、内存采样和独立内容校验结果；现有元数据测试不代表大文件传输的内存测量。macOS 拖放待 Mac 空闲后验证。

### 操作记录

手机下拉通知栏时，界面检查曾误判为锁屏；用户说明实际未锁屏。复测应先确认通知栏已收起并显示 Trand，不能把通知栏遮挡当作锁屏故障。系统文件选择器还曾显示文件管理器使用条款，已由用户自行处理。本轮 Windows 自动化工具限制跨窗口拖放，因此真实拖放由用户完成；该限制不代表应用不支持拖放。

## 2026-12-20 三端批量传输

Windows、Mac mini（Apple Silicon）和 Android 17 手机两两互传。每批 23 项，接收方只选前 20 项，共 1 个 1 GiB 文件和 19 个 4 KiB 文件，合计 1,073,819,648 字节。桌面使用 release 版 `batch_probe`，手机使用调试 APK、JNI 和仪器测试。均为局域网 QUIC Direct，SSH 和 ADB 传递测试指令和私密票据，未更改 TUN 或防火墙。

| 方向 | 秒 | MiB/s | 计时点 |
| --- | ---: | ---: | --- |
| Mac → Windows | 59.606 | 17.18 | 接受至完成 |
| Windows → Mac | 98.600 | 10.39 | 接受至完成 |
| Android → Windows | 64.604 | 15.85 | 接受至完成 |
| Windows → Android | 105.242 | 9.73 | 发出清单至保存回执 |
| Android → Mac | 67.200 | 15.24 | 接受至完成 |
| Mac → Android | 约 105 | 约 9.75 | 手机发完与收完两次采样之差，包含桌面复核和换向开销 |

上述各方向单次通过，个别测试同时占用网络。每项传输校验 BLAKE3，发送端检查保存回执。桌面在独立临时目录核对落盘数量、长度并重读计算 BLAKE3，与预期零流比较。手机使用 ACTION_SEND_MULTIPLE 输入，测试用可清理的 MediaStore 文档代替系统选目录，并逐字节验证保存的 20 份文件及大小。未覆盖真实目录选择器授权和所有文档提供程序的重名行为。测试数据为合成零文件，不代表普通文件的磁盘读取成本。

Windows 与 Mac 首轮双向峰值工作集和 RSS 分别为 21.90 MiB、19.55 MiB。加入并发上限协商后，另用 256 MiB 主文件复测两端，Mac → Windows 19.191 秒（13.34 MiB/s），19 个小文件在 1.190 秒时已全部保存，Windows → Mac 25.000 秒（10.24 MiB/s）。手机对 Windows 的发完、收完 PSS 为 138191、130921 KiB，对 Mac 为 142790、148126 KiB，均为采样值。Windows 回传时手机退到后台，约 777 MiB 时仍有前台服务，最终通过，结束后缓存目录占用 3.5 KiB，未发现活跃前台服务。

### 锁屏与回归

手机与 Windows 单独再跑一轮同样的 23 选 20 测试。启动后约 8 秒，在确认 Trand 位于前台时息屏，系统记录 Dozing、前台服务和通知。Android → Windows 用时 62.995 秒（16.26 MiB/s），Windows → Android 从发出清单至收到回执 75.411 秒（13.58 MiB/s）。两端校验和结束消息均通过。手机两次 PSS 采样 140578、133272 KiB。结束后仍为 Dozing，缓存目录共 3.5 KiB，无活跃前台服务。本轮手机连接 USB，不能推断长时间深度休眠表现。

Android 首次跑批量探针时，双方均已报告保存，测试双方发送了相同的结束文字，未收到预期的另一条消息。修正为手机等待桌面端的 done 并回复 verified，重测通过。另测手机分享草稿清除与长消息分段通过。手机测试 APK 已移除，保留主应用。

Windows 工作区 28 项测试通过，2 项忽略。格式、Clippy、CLI 帮助与版本检查通过。Mac 的 5 项批量回归通过。Android 调试包通过 APK 签名及 16 KiB 对齐检查。保持既有 TUN 配置。

### 调度对比

Windows 回环双向各一轮，每方向 256 MiB + 19 × 4 KiB，默认阈值以 16 MiB、256 MiB 分档。小文件完成时间从接受到首次观察到 19 项均已保存，受 200 ms 状态采样周期影响。内存记录加入方进程峰值工作集。

| 每方向并发上限 | 两方向吞吐量 MiB/s | 小文件完成秒数 | 峰值 MiB |
| --- | --- | --- | ---: |
| 1 | 142.75 / 116.71 | 1.794 / 2.194 | 19.97 |
| 2 | 160.00 / 141.87 | 0.399 / 0.398 | 20.02 |
| 3 | 159.73 / 161.72 | 0.198 / 0.181 | 20.48 |

混合负载保留 3 路上限以减少小文件等待，每方向最多 1 个大文件，大小未知按大文件准备。该对比不能证明阈值对每种存储和网络均最优。未人为填满手机磁盘。

### 复测

运行 `cargo build --locked --release -p trand-core --example batch_probe`。桌面发起端使用 `batch_probe host <本机IPv4> 1024 [并发上限]`，将标准输出的单次票据经可信通道送入另一端 `batch_probe join <本机IPv4> 1024 [并发上限]` 的标准输入，勿将票据写入日志。两端主文件大小须相同。统计在标准错误输出。

手机联测先安装同次构建的调试与测试 APK，确保无个人会话。Windows 在 PowerShell 7 运行 `./scripts/bench-batch.ps1 -LocalIP <Windows局域网IPv4>`。该脚本会使用临时文档，运行结束测试自行清理。使用 `cargo test --locked -p trand-core batch::` 检查旧版基础会话、同名与部分接收、取消、延迟回执、协商上限及重试预算。旧版测试使用未启动批量扩展的连接对端。

## 2026-12-18 Android ARM64 真机回归

OPPO Find X9（Android 17、API 37、arm64-v8a）在校园 Wi-Fi 创建邀请。Windows 和 Mac mini 分别加入。ADB 仅负责启动手机上的 release 版 `chat_probe`、准备样本和采集指标，测试负载走 Wi-Fi。每种大小各建立一次会话，均为 `Direct`，先由手机发出再反向传输。没有更改防火墙、TUN 或校园网出口。

| 发送端 → 接收端 | 4 KiB | 1 GiB | 1 GiB 平均速度 |
| --- | ---: | ---: | ---: |
| OPPO → Windows | 30.73 ms | 135.59 s | 7.55 MiB/s |
| Windows → OPPO | 39.70 ms | 133.96 s | 7.64 MiB/s |
| OPPO → Mac | 27.26 ms | 106.85 s | 9.58 MiB/s |
| Mac → OPPO | 113.79 ms | 167.49 s | 6.11 MiB/s |

每项计时取发送端请求至保存回执的单次耗时。手机每次会话先同时收发三组文字，包括中文、表情、链接、多行代码和 64 KiB 边界，逐条比较并验证回执，最后验证断开。1 GiB 会话中约每 900 ms 采样手机测试进程的 VmHWM，配对 Windows 时最高 29.07 MiB，配对 Mac 时最高 28.39 MiB。Windows 测试进程峰值工作集 21.36 MiB，Mac 测试进程峰值 RSS 17.88 MiB。以上不包含 Compose 界面或文档提供程序开销。

四个方向的 BLAKE3 均与下方桌面样本一致。每份收件另外核对了 SHA-256。

- 4 KiB 为 `00a2540be91611b3353466dbf5e2a23b185aacefc51bf3acc5cff1f1376060b8`
- 1 GiB 为 `5c9d2181d35904dcdef6dbe4da5ebc7b3da1692e9f0f7bdbbfcd1c6bedadb7b3`

独立探针没有 JVM，网络库探测 Android 上下文时打印了可恢复的 `android context was not initialized`，进程继续完成所有收发并正常退出。APK 在首次连接前通过 JNI 注册 Application 全局引用。调试 APK 通过签名及 16 KiB ZIP 对齐检查。

### OPPO 已安装 APK 联测

在 OPPO 安装 Trand 和 AndroidX 测试包。由 APK 创建邀请，Windows 和 Mac 分别作为加入端，两次均报告 `Direct`，每次两个测试全部通过。覆盖分享文字草稿与清空、三轮双向文字、送达确认、分享文件 Intent、MediaStore 文档读写和断开后清空。手机逐字节检查收件，Windows 比较 SHA-256，Mac 用 cmp 比对。4 KiB 零值样本的 BLAKE3 为 `b6fb73fc46938c981e2b0b4b1ef282adcfc89854d01bfe3972fdc4785b41b2c7`。

| 桌面对端 | 三轮双向文字 | 桌面接收 4 KiB | 桌面发送 4 KiB |
| --- | ---: | ---: | ---: |
| Windows | 395.09 ms | 143.79 ms | 114.82 ms |
| Mac mini | 251.04 ms | 184.86 ms | 195.53 ms |

上表为桌面探针单次计时，包含应用事件处理及测试轮询。1 GiB 数据来自独立探针，未通过 APK 界面重复大文件测试。

另用 ACTION_SEND 启动手机实际界面，验证文字进入草稿、创建邀请和结束后清空。随后手机主动加入 Mac 创建的会话，收到 Mac 文字，发送分享草稿后显示「已送达」。系统「选择文件」和「另存为」均成功打开并取消。后者显示「已拒绝」，仍可收到 Mac 的下一条消息。结束会话后回到首页。实际文件内容校验由上述 MediaStore 测试完成，未在系统选择器中选取个人文件，也未手动从第三方应用的分享菜单进入。联测结束已卸载测试包，保留 Trand 主应用。

应用层复测使用 `android/gradlew.bat -p android :app:assembleDebug :app:assembleDebugAndroidTest` 生成两个包。在已授权的手机安装这两个调试包后，使用 `adb shell am instrument -w -r -e peer true dev.trand.app.test/androidx.test.runner.AndroidJUnitRunner`，将测试状态中的一次性 pair 值通过标准输入传给桌面 `chat_probe join`。桌面端输入为 4096 个零字节，输出须为新路径。不要保存带邀请的原始测试输出。

## 2026-12-18 临时会话回归

Windows 以加入端运行，Apple Silicon Mac mini 创建邀请。两端指定校园网 WLAN 的 IPv4 地址，使用 release 构建的 `trand-core/examples/chat_probe.rs`。未修改防火墙、TUN 或路由器。每种文件大小各建一次会话，两端均报告 `Direct`。本轮验证会话核心，没有模拟断开学校外网，也没有在两台机器上手动操作图形界面。

每次连接两端同时发送三轮内容，包括中文、表情、多行代码、链接和恰好 65,536 字节的消息，逐条匹配并等待回执。Windows 侧三轮共耗时分别为 95.00 ms、86.05 ms。随后在同一连接先后传输两个方向的文件，最后 Windows 发结束消息并关闭，Mac 检测到断开。所有步骤成功。

| 样本 | Mac → Windows | Windows → Mac | Windows 峰值工作集 | Mac 峰值 RSS |
| --- | ---: | ---: | ---: | ---: |
| 4 KiB | 24.36 ms | 19.98 ms | 19.00 MiB | 13.30 MiB |
| 1 GiB | 61.48 s（16.65 MiB/s） | 60.10 s（17.04 MiB/s） | 21.31 MiB | 17.69 MiB |

时间从发送文件请求到收到保存回执，每方向单次测量。内存统计覆盖该大小的完整双向测试进程，Windows 每 100 ms 读取 PeakWorkingSet64，Mac 使用 `/usr/bin/time -l`。数值不包含桌面渲染。双方发送及接收的 BLAKE3 与独立 `b3sum` 复核结果一致。

- 4 KiB 为 `ca8af71500616f5d7f2626e89215f9c8799d12e97c81881ea956f329b03acf66`
- 1 GiB 为 `74a9d3400fc3d00bda2494cff1041995f544cfca9068a678a36ae88b499ee8f4`

复测时两端先执行 `cargo build --release --locked -p trand-core --example chat_probe`。在 Mac 运行 `chat_probe host <本机IP> <测试源文件> <新收件路径>`，将标准输出首行通过私密通道传给 Windows 的 `chat_probe join <本机IP> <测试源文件> <新收件路径>` 标准输入。测试程序自动接收一个样本，仅用于受控测试。不要把邀请写入报告或公开日志。桌面应用要求接收者确认保存。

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

## Windows 与 Mac mini 联测（2026-12-18）

两端从 `d04e014` 构建 Trand 0.1.0 release，基线为 Sendme 0.37.2，独立校验使用 b3sum 1.8.9。Windows WLAN 与 Mac mini（arm64，macOS 27.2.1，en1）在同一局域网，保留外网和原有隧道接口（Windows Meta、Mac utun4）。两端绑定各自的局域网 IPv4，禁用中继。未独立确认 Mac 隧道所属程序，本轮不计入双端关闭 TUN 的基线。

Windows WLAN 使用公用网络配置。原配置下 Mac → Windows 的 4 KiB 文件均通过校验，Windows → Mac 的 Sendme 接收超时，Trand 在 QUIC 握手阶段超时，均约 30 秒。Windows 发送文件时由 Mac 发起连接。仅为这台 Mac 到 Windows WLAN 上两个程序的 UDP 入站添加临时允许规则后，复测结果如下。

4 KiB 双向各三轮，两款工具共 12 次收件的大小和 BLAKE3 均匹配。按接收进程总用时取中位数，Windows → Mac 的 Sendme 为 60 ms，Trand 为 40 ms（Mac 计时分辨率 10 ms）。Mac → Windows 分别为 4305 ms 和 3495 ms。Trand 在 Windows 接收时绑定端点用了 3191–3210 ms，握手用了 62–192 ms。小文件延迟主要发生在绑定阶段。

1 GiB 使用相同随机样本，反向测试前通过 SSH 在 Mac 预置源文件。下表各项均为三轮中位数。Windows 按约 10 ms 间隔采样进程峰值工作集，Mac 以 `/usr/bin/time -l` 记录最大驻留内存。路径来自工具输出，Sendme 未明确报告路径。

| 方向 | 工具 | 接收总用时（秒） | 端到端吞吐（MiB/s） | Windows 峰值工作集（MiB） | Mac 最大驻留内存（MiB） | 大小与 BLAKE3 | 路径 |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- |
| Windows → Mac | Sendme | 65.85 | 15.55 | 23.3 | 17.6 | 3/3 | 未知 |
| Windows → Mac | Trand | 62.06 | 16.50 | 21.1 | 14.4 | 3/3 | 直连 |
| Mac → Windows | Sendme | 65.15 | 15.72 | 23.2 | 18.5 | 3/3 | 未知 |
| Mac → Windows | Trand | 67.18 | 15.24 | 19.1 | 16.5 | 3/3 | 直连 |

测试后删除两条临时规则并核对活动策略。另起一轮 Mac → Windows 的 Trand 传输，观察到临时文件达到 16.5 MiB 后终止本轮 Mac 发送进程。Windows 报读取超时，退出码 1，收件目录为空。该项模拟发送进程中止。物理断网、保留局域网断开外网、双端关闭 TUN 及各端单独开启 Clash TUN 仍待验证。

## Windows 端点绑定优化回归（2026-12-18）

### 原因与复现

iroh 1.6.0 创建端点时通过 netwatch 0.20.3 枚举接口。netdev 0.48.1 在 Windows 邻居表缺少网关硬件地址时同步调用 `SendARP`，可能等待数秒。使用本地补丁后仅查询邻居表，保留网关 IP。未更改 QUIC、超时、票据、校验或计时边界。

以下为同机分项探测的单次样本，测量内容有重叠，不能相加。修复前 UDP 绑定 1.68 ms，DNS 初始化 0.10 ms，默认路由查询 8.42 ms，网卡枚举 2169 ms，网络监控初始化 4200 ms。修复后网卡枚举 4.04 ms，网络监控初始化 13.55 ms。没有按网卡追踪 ARP，因此无法确定具体哪一个网关没有响应。

用下面的命令单独运行 Windows 诊断。两个测试显式引用 iroh 已依赖的 netdev 和 netwatch，用于测量各组件。常规测试跳过依赖实机网络和耗时阈值的用例。

```powershell
$env:TRAND_BENCH_IP = Read-Host '本机 WLAN 的局域网 IPv4'
cargo test --locked --release -p trand-core windows_ -- --ignored --nocapture --test-threads=1
```

同一进程内每种模式、每个角色各创建并关闭 10 个端点。下表单位为 ms，斜线前为中位数，后为最大值。六组中位数均低于 100 ms。

| 绑定方式 | 发送端 | 接收端 |
| --- | ---: | ---: |
| WLAN | 14.54 / 109.68 | 18.32 / 26.68 |
| 回环 | 15.56 / 18.51 | 15.82 / 18.06 |
| 自动 | 14.63 / 20.97 | 14.20 / 15.73 |

### 双机结果

两端用同一修复版源码和锁文件构建 release。Mac 校验源码包 SHA-256 后编译。沿用前一节的局域网、原有隧道接口、临时入站规则范围、工具版本和样本。每次传输均启动新进程，Windows 发送端绑定时间发生在交出票据之前，不计入 Mac 收件总用时。

4 KiB 测试中 Trand 双向各 10 次均直连，Sendme 双向各 3 次均禁用中继、实际路径未知。26 次收件大小和 BLAKE3 全部匹配。下表单位为 ms。

| 方向 | Trand 原收件中位数 | Trand 新收件中位数 / 最慢 | Windows 新绑定中位数 / 最慢 | Sendme 收件中位数 / 最慢 |
| --- | ---: | ---: | ---: | ---: |
| Windows → Mac | 40 | 50 / 60 | 31.28 / 35.21 | 60 / 80 |
| Mac → Windows | 3495 | 109 / 139 | 38.48 / 48.17 | 4300 / 4538 |

1 GiB 每个方向、每款工具各 3 次。全部通过大小与 BLAKE3 校验，Trand 均为直连，Sendme 禁用中继、路径未知。沿用上节的内存测量口径，吞吐和内存取中位数。

| 方向 | 工具 | 收件中位数 / 最慢（秒） | 吞吐（MiB/s） | Windows 峰值工作集（MiB） | Mac 最大驻留内存（MiB） |
| --- | --- | ---: | ---: | ---: | ---: |
| Windows → Mac | Sendme | 67.98 / 79.20 | 15.06 | 23.1 | 17.5 |
| Windows → Mac | Trand | 62.56 / 64.79 | 16.37 | 21.3 | 14.4 |
| Mac → Windows | Sendme | 66.43 / 68.88 | 15.42 | 23.0 | 18.5 |
| Mac → Windows | Trand | 65.15 / 119.35 | 15.72 | 19.1 | 17.6 |

相比原版，Trand 两个方向的吞吐中位数分别变化 −0.8% 和 +3.1%。大文件测试中 Windows 发送端绑定中位数 70.49 ms，最大 171.45 ms，接收端中位数 80.99 ms，最大 83.44 ms。Mac → Windows 第二轮仅 8.58 MiB/s，该轮绑定 78 ms，握手 13 ms，数据阶段 119.15 秒，波动原因未确定。三轮全部计入结果。

另在观察到临时文件增长后中止发送进程。Windows → Mac 在 22.5 MiB 时触发，Mac → Windows 在 17.5 MiB 时触发。两端接收进程均报读取超时，退出码为 1，收件目录为空。已核对临时防火墙规则全部移除。默认入站策略仍可能阻止 Windows 发送文件。

## Windows 默认防火墙下主动发送（2026-12-18）

Mac 先运行接收脚本，Windows 再运行发送脚本，按提示粘贴 Mac 输出中 `ticket=` 后的 `trand2-` 票据。以下使用示例 IP，实际测试请替换成本机地址。每轮收件使用新路径。将文件名换成 `random-1073741824.bin` 可测大文件。

```bash
mkdir -p target/bench/push-trial
RECEIVER_TICKET=1 NETWORK=online bash scripts/bench-macos.sh trand receive ./target/bench/push-trial/random-4096.bin 192.168.1.21
```

```powershell
.\scripts\bench-windows.ps1 -Tool trand -Role send -ReceiverTicket -BindAddress 192.168.1.20 -File .\target\bench\input\random-4096.bin -Network online
```

两端使用同一份 release 源码构建 Trand 0.1.0，独立校验使用 b3sum 1.8.9。保留现有局域网和隧道配置。Windows WLAN 属于公用网络，防火墙开启。新模式中 Mac 接收进程先启动，端到端吞吐以 Mac 接收进程总时间计算，包含票据交接。正式轮次通过 SSH 自动交接票据，数据使用 QUIC 直连。手动粘贴时，等待用户操作会拉长接收总时间。

4 KiB 指定 WLAN 地址连续 10 次全部直连，大小和 BLAKE3 均匹配。Mac 接收进程中位数 110 ms，最慢 130 ms。Windows 绑定中位数 37.47 ms，最慢 44.59 ms。另在省略两端 `--bind` 及通过两端基准脚本交接票据时各通过一次。自动化工具有一轮 Windows 进程起止时间差异常，不使用该字段统计。绑定及握手按 CLI 内部计时，收件总时间按 Mac 的 `time -l` 计量。

| Windows → Mac | Mac 收件时间（秒） | 吞吐（MiB/s） | Windows 绑定（ms） | 握手（ms） | Windows 峰值工作集（MiB） | Mac 最大驻留内存（MiB） |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 GiB 第 1 轮 | 64.28 | 15.93 | 43.72 | 10.37 | 21.42 | 14.08 |
| 1 GiB 第 2 轮 | 64.52 | 15.87 | 54.39 | 14.59 | 21.40 | 14.08 |
| 1 GiB 第 3 轮 | 76.96 | 13.31 | 99.08 | 12.69 | 21.29 | 14.31 |

三轮均直连且大小和 BLAKE3 匹配。吞吐中位数比临时放行 Windows 入站的上一版（16.37 MiB/s）低约 3.1%。另在 Mac 临时文件达到 24.25 MiB 时终止 Windows 发送进程，Mac 报读取超时，退出码 1，收件目录为空。测试前后均未发现针对 trand.exe 的活动应用规则，全程未修改防火墙。

兼容性验证中，上版和新版 Mac 使用发送票据向新版 Windows 各发送一次 4 KiB 文件，均直连且通过独立校验。新版 Mac → Windows 的 1 GiB 也全部直连并通过校验，三轮分别用时 178.17、60.11 和 60.27 秒。第一轮与中断测试部分重叠，未确定变慢的原因，仍纳入统计。吞吐中位数为 16.99 MiB/s，Windows 峰值工作集中位数为 19.13 MiB，Mac 最大驻留内存中位数为 17.67 MiB。Windows 绑定中位数 46.59 ms，最慢 171.80 ms。

Windows 回环复用已消费的接收票据时握手超时，发送进程退出码 1，原收件哈希未变。自动化测试通过 Tokio 的 `test-util` 特性推进虚拟时间，验证接收方在五分钟后停止等待，正式构建不启用该测试特性。

## 双机矩阵脚本

两端先用相同提交构建 release，Mac 另同步本次的 `scripts/bench-macos.sh`。Mac 仓库放在用户主目录的直接子目录中。在两端的 `target/bench/input` 预置相同的 `random-4096.bin` 和 `random-1073741824.bin`。Windows 将 Sendme 和 b3sum 放入 `target/bench/tools`，Mac 使用 `target/bench/tools/bin`。Windows 需能通过密钥登录 Mac，并在 `target/bench/mac_known_hosts` 中保存已当面核验的主机公钥。

以下在 Windows 的 PowerShell 7 运行。先在两台设备上确认实际 TUN 状态，按实际情况填写参数。脚本不会自行更改代理或防火墙。地址、账号与仓库名均为示例。

```powershell
$pair = @{
    WindowsIP = '192.168.1.20'
    MacIP = '192.168.1.21'
    MacUser = 'tester'
    MacRepo = 'trand'
}
.\scripts\bench-pair.ps1 @pair -WindowsTun on -MacTun off
.\scripts\bench-pair.ps1 @pair -WindowsTun off -MacTun off -Rounds 3
```

每轮按方向和大小依次运行 Sendme、Trand。Windows 始终主动建立 Trand 连接，发件使用接收票据，收件使用发送票据。SSH 仅用于控制测试、交接票据和获取指标。每次在 `target/bench/pair-*` 的独立目录下运行，Windows 保存工具版本及逐次 `results.jsonl`。检查 `status`、`stage` 和 `path` 判断每项是否通过。单项失败不终止其他测试。可通过 `-CheckState` 传入在状态不匹配时抛出异常的检查脚本块。

无外网测试须从联网的 Windows 本地控制台启动。先关闭双方 TUN，保留系统代理原设置。预检完成且控制台提示后，只断开路由器的外网出口。不要关闭 Wi-Fi 或局域网。看到恢复提示或脚本异常时立即恢复外网。

```powershell
.\scripts\bench-offline-pair.ps1 @pair -PreflightOnly
.\scripts\bench-offline-pair.ps1 @pair
```

监控日志保存在 Windows 的 `target/bench/uplink-*.csv`。监控通过 SSH 确认局域网连接，在两台设备上绕过系统 HTTP 代理，分别检查按域名访问的 HTTPS 站点和预先固定 IPv4、保留 TLS 主机名校验的站点。任何 HTTP 响应均表明存在外网连接。只有两端连续两轮全部探测失败、局域网仍可用且操作人员实际断开上联时才认可无外网结果。测试中出现外网恢复、SSH 失联或监控中断时弃用该批次。

### Clash Verge 双机实测（2026-12-18）

[逐轮数据](lan-matrix-2026-12-18.csv) 中，`from` 表示文件来源，`win_peak` 和 `mac_rss` 分别是 Windows 峰值工作集和 Mac 最大驻留内存，单位均为字节。`receiver_ms` 是接收进程总用时，超时行表示等待到失败的时间。未取得的指标留空。

Windows 与 Mac mini 使用 `b0f57fa` 的 Trand 0.1.0 release、Sendme 0.37.2 和 b3sum 1.8.9。Windows 绑定 WLAN，Mac 绑定 en1。保留系统代理与原防火墙设置，通过本地控制接口读取两端实际 TUN 状态，切换后检查网卡及局域网路由，每次传输前后再读开关。测试开始时双方均开启 TUN。两款工具均禁用中继。

联网条件下 Trand 24/24 次直连，收件长度和独立 BLAKE3 均匹配。表中双关为三轮中位数，其余组合每方向、每种大小各一轮。绑定时间取每行全部 Trand 传输的 Windows 端中位数。收件计时包含接收端出票后等待自动交接的时间。

| Windows TUN | Mac TUN | 直连校验 | Windows 绑定（ms） | 4 KiB Windows → Mac（ms） | 4 KiB Mac → Windows（ms） | 1 GiB Windows → Mac（MiB/s） | 1 GiB Mac → Windows（MiB/s） |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 开 | 开 | 4/4 | 47.93 | 130 | 92 | 16.41 | 16.89 |
| 开 | 关 | 4/4 | 59.70 | 150 | 130 | 14.37 | 17.21 |
| 关 | 开 | 4/4 | 51.14 | 140 | 101 | 16.39 | 17.21 |
| 关 | 关 | 12/12 | 48.95 | 130 | 108 | 16.77 | 14.81 |

Windows 绑定最慢 91.70 ms。双关基线的 Mac → Windows 大文件吞吐分别为 10.84、16.07、14.81 MiB/s。单轮组合不足以判断 TUN 对吞吐的影响。

Sendme 的 Windows → Mac 共 12 次，Mac 接收进程均在约 30 秒后报告超时，未确认路径。Mac → Windows 共 12 次，均通过长度和哈希校验，工具未明确报告路径。按上表顺序，1 GiB 吞吐为 15.33、15.60、16.35、15.54 MiB/s。Sendme 使用发送方出票，Windows 发件时连接发起方向与 Trand 相反。

### 无外网预检（2026-12-18）

双方关闭 TUN 后，固定 IPv4 的 HTTPS 探测和基于域名的探测均有成功响应，局域网 SSH 正常。等待窗口内 64 次采样均显示两端仍可联网，未观察到外网出口断开。脚本超时退出，未执行离线传输，该项待实测。已恢复并核对双方 TUN 开启、系统代理开启，Windows 无 Trand 或 Sendme 应用放行规则。已清理本轮 18 份大文件收件副本。

## Android 与跨网络

- Android 接入后，在真机上测试 Android ↔ Windows 和 Android ↔ macOS。每对设备双向传输两种大小的文件，覆盖系统文件选择和收件保存，核对哈希。
- 中继接入后，用两个独立网络测试跨网直连，再在可控环境中让直连不可达以验证中继回退。记录实际路径、连接耗时和吞吐，核对最终文件哈希。

## 2026-12-20 附近发现与配对回归

在校园 WLAN 上用 Windows 和 Mac mini 运行 release 版 `chat_probe pair-host|pair-join IP input output`，通过标准输入交接一次性配对码。测试进程自动同意并在内存中记住设备，结束第一轮后重新创建端点，加入方从设备列表发起连接。各次会话均为 QUIC Direct，未使用中继，也未添加防火墙规则。

- 首次发现单独运行 `observe IP` 约 12 秒。两台机器均显示 0 台，局域网组播和广播在这次环境中未实现首次发现。Windows 两个回环进程在第二次刷新后均显示 1 台。不能据此确定校园网的具体过滤位置。
- 两端互换出码方，各完成三轮双向文字和双向 4 KiB，双方均在约 2.02 秒重新发现，约 2.06 秒完成免确认重连。该时间从重新打开附近页面起算，包含测试进程自动点选。定向查询依赖先前验证过的地址仍可达。
- 在交给 Windows 的配对码中将 Mac 首选端口改为不可用端口。日志记录 reverse=true，反向发起直连成功。Mac → Windows 4 KiB 发送耗时 19.56 ms，Windows → Mac 20.97 ms。两端与源文件的 b3sum 均为 `ca8af71500616f5d7f2626e89215f9c8799d12e97c81881ea956f329b03acf66`。该场景模拟端口故障。
- 同一会话双向传输 1 GiB 随机文件，按发送端调用计时。Mac → Windows 36.42 秒，28.12 MiB/s。Windows → Mac 41.27 秒，24.81 MiB/s。Windows 峰值工作集 21.61 MiB，Mac 最大 RSS 17.38 MiB。独立 b3sum 对源文件和两份接收文件均得到 `74a9d3400fc3d00bda2494cff1041995f544cfca9068a678a36ae88b499ee8f4`。传完后约 2.09 秒完成可信重连。
- Windows 工作区 22 项通过，2 项忽略。覆盖新生成的配对码渲染与图像解码、伪造凭证拒绝、双方确认、信任及撤销。Windows、macOS 应用与 Android ARM64 调试包构建成功。Mac 编译提示依赖 block 0.1.6 未来版本兼容性警告。
- 本轮 ADB 未检测到手机。待测项目包括真实相机互扫、权限弹窗、跨进程可信重连、Android ↔ Windows 和 Android ↔ macOS 双向传输。以上探针结果不覆盖相机、平台凭证持久化或手机端交互。

## 2026-12-20 Android 新版配对与文件联测

OPPO Find X9 保留应用数据覆盖安装调试版，Windows 和 Mac mini 分别运行 release 版 `chat_probe pair-join`。手机在 AndroidX Test 中调用实际 ChatModel、JNI 和 MediaStore，生成 768 × 768 的二维码并用 ZXing 解码。ADB 将解码结果通过标准输入交给桌面探针。会话数据走校园 Wi-Fi，未配置端口转发或调整防火墙。

复测时使用没有已记住设备的测试配置。给上文的 instrumentation 命令加 `-e nearby true`，桌面输入为 4 KiB 全零文件；增加 `-e large true` 时两端改用 1 GiB 全零文件。测试自动确认配对并记住对方，传输结束后重建端点，桌面从附近列表发起重连，手机从系统保护的存储重新加载信任。第二次会话结束后撤销测试信任并清理手机创建的文档。测试状态包含一次性凭证，采集前过滤整行。

每轮包含三组双向文字（含中文、表情、换行与 64 KiB 边界）、双向文件、会话清空和重连。桌面记录收发调用耗时，手机先发送。回传计时包含手机写入目标文档和确认保存，未计入最后独立读回比对。两端 BLAKE3 相同，手机逐块核对全部内容和 EOF，Windows 用 SHA-256、Mac 用 cmp 再比对本机输入输出。

| 方向 | 4 KiB | 1 GiB | 1 GiB 平均速度 |
| --- | ---: | ---: | ---: |
| Android → Windows | 113 ms | 69.61 s | 14.71 MiB/s |
| Windows → Android | 144 ms | 56.73 s | 18.05 MiB/s |
| Android → Mac | 146 ms | 71.85 s | 14.25 MiB/s |
| Mac → Android | 170 ms | 91.64 s | 11.17 MiB/s |

四轮成功会话均为 Direct。Windows 两轮重连为 2.09 和 2.15 秒，Mac 两轮为 2.08 和 2.09 秒。4 KiB 的 BLAKE3 为 `b6fb73fc46938c981e2b0b4b1ef282adcfc89854d01bfe3972fdc4785b41b2c7`，1 GiB 为 `94b4ec39d8d42ebda685fbb5429e8ab0086e65245e750142c1eea36a26abc24d`。

Mac 的 1 GiB 首轮另有一次失败。桌面报 data read timed out，手机测试进程的所有线程均停在 get_signal，切回前台后测试才返回超时。此前三个成功场景直接运行 ChatModel。随后将 nearby 测试改成使用前台 MainActivity 的 ViewModel，测试期间保持屏幕常亮，Mac 重试成功。未修改系统休眠或网络策略。无法据此保证后台大文件传输稳定。

Windows 组手机 PSS 采样约 84–104 MiB，前台 Mac 组手机 PSS 采样约 654–663 MiB，其中 Native Heap 约 544–549 MiB。前台运行还显示了 64 KiB 长消息，需分开分析界面和传输内存。以上为 dumpsys meminfo 离散采样，不代表峰值。Mac 重试进程最大 RSS 20.03 MiB。

另做真实摄像头联测。Windows 桌面版显示二维码，OPPO 手机通过 Trand「扫一扫」进入会话，用户确认文字已收到。此项覆盖 Android 扫 Windows 屏幕，未实测桌面相机或 Mac 屏幕扫码。已移除临时测试包，保留新版主应用。

## 2026-12-20 Android 内存与后台传输回归

OPPO Find X9（Android 17、ARM64）和 Windows 在校园 Wi-Fi 上运行。旧版为 deb7bfd 对应的调试版，新版使用同一 SDK、相同调试配置与 release Rust 库。ADB 启动 AndroidX Test 和交接一次性邀请，文件走局域网 QUIC Direct。旧版基线只改测试驱动和桌面探针。测试不写入个人文档。以下均为单机样本。

### 内存对照

每个场景分别启动三次应用测试。进入聊天后采一次，显示阶段每秒采一次共三次，传文件时约每秒采一次，结束会话 30 秒后另采一次。Android Debug.MemoryInfo 的 totalPss 从 KiB 换算到 MiB。表中各格均为三轮中位数，最高采样不含关闭后读数，不能代表连续观测的绝对峰值。

| 场景 | 旧版最高 PSS | 新版最高 PSS | 旧版关闭后 | 新版关闭后 |
| --- | ---: | ---: | ---: | ---: |
| 空会话 | 124.9 | 122.7 | 122.4 | 122.0 |
| 双向各一条 64 KiB 连续文字 | 638.8 | 124.9 | 640.9 | 124.7 |
| 手机发送 1 GiB 全零文件 | 135.6 | 142.4 | 127.6 | 141.0 |
| 上述长消息再发文件 | 656.0 | 152.3 | 649.5 | 146.1 |

混合场景旧版三轮最高采样为 672414、669332、671697 KiB，新版为 155988、157784、153440 KiB，中位数下降 76.8%。新版混合场景关闭后依次为 145.1、151.9、146.1 MiB，没有逐轮增加。单独发送文件的中位数上升约 6.7 MiB。旧版只展示长消息就能复现高占用，分段显示后降至接近空会话。本次未跟踪具体的原生分配栈，也未覆盖在编辑框中手动粘贴超长草稿的开销。

Windows 端从接受请求到校验完成的耗时（秒）如下。每轮接收 1 GiB，均独立校验。旧版用 b3sum，新版用 SHA-256。BLAKE3 为 `94b4ec39d8d42ebda685fbb5429e8ab0086e65245e750142c1eea36a26abc24d`。传输耗时有波动，未控制校园网其他流量。

| 场景 | 旧版三轮 | 新版三轮 | 中位吞吐变化（MiB/s） |
| --- | --- | --- | --- |
| 仅文件 | 62.17 / 62.35 / 61.18 | 69.18 / 113.34 / 63.37 | 16.47 → 14.80 |
| 混合 | 62.32 / 63.41 / 124.11 | 65.41 / 81.01 / 62.30 | 16.15 → 15.65 |

旧版另有一次文件场景在发送前进程被系统终止，未计入成功的三轮。内存对照完成后另修正了 JNI 关闭连接的时序，未在此修正后重复整套内存对照。

### 后台与退出

新版在实际 MainActivity 进入会话，后台用例不设置测试常亮。通过 Activity 生命周期确认界面已停止。验证发送端读取文件、接收端校验后写入 MediaStore 和保存回执。每次发送的全零文件在电脑上再次核对。手机接收的全零文件按块读回对比及检查 EOF。未改变校园网出口或全局省电设置。仅按用户授权为 Trand 开启通知和后台活动权限，后者在锁屏首轮失败后调整。

- Windows 双向 1 GiB。手机 → Windows 62.63 秒（16.35 MiB/s），Windows → 手机 68.85 秒（14.87 MiB/s）。手机接受回传后触发系统返回，界面停止后接收成功。系统记录中可见前台服务、传输通知及局部唤醒锁。此前未授予通知权限时 12 轮内存测试也都完成。
- 通过 finishAndRemoveTask 从最近任务移除实际界面，确认 Activity 停止、前台服务在运行，手机 → Windows 1 GiB 耗时 69.58 秒（14.72 MiB/s）。独立 SHA-256 一致，任务结束后回到空会话状态、服务停止。未模拟系统强杀。
- Windows 主动拒收和连接主动关闭两项通过。后者模拟对端消失，未物理切断 Wi-Fi。主动结束会话测试先点「继续传输」，再点「取消传输并退出」。首轮 Android 已退出，Windows 等待关闭超时。将 JNI 会话改为收到取消信号后先停止任务并等待 QUIC 端点关闭，真机复测两端通过。
- Mac 双向 1 GiB。手机在接收回传文件时切到后台，手机 → Mac 71.72 秒（14.28 MiB/s），Mac → 手机 82.82 秒（12.36 MiB/s）。另用不启动 Activity 的原测试路径重测，手机 → Mac 76.37 秒（13.41 MiB/s），Mac → 手机 77.30 秒（13.25 MiB/s）。均为 Direct，双方 BLAKE3 和独立内容比对通过。无界面测试由 instrumentation 启动，不代表普通应用可从任意后台状态启动服务。
- 锁屏延迟接收。Windows 在收到请求后等 35 秒才接受。OPPO「智能模式」下，虽然服务和唤醒锁存在，进程各线程仍进入 get_signal，采样中断，连接超时。经用户授权，仅对 Trand 改为「允许后台活动」。手机保持锁屏（Dozing，USB 连接），延迟 35 秒后成功发送 1 GiB，接受后耗时 65.96 秒（15.52 MiB/s），SHA-256 一致。Mac 在相同设置下等待 35 秒再接收，手机 → Mac 1 GiB 耗时 68.22 秒（15.01 MiB/s），BLAKE3 和 cmp 比对通过。以上覆盖普通锁屏，不能推断长时间深度休眠或系统强杀后的行为。
- 等待接收超时。默认智能模式下，应用退到后台后暂停采样，回到前台才完成清理，测试历时 363.32 秒。开启后台活动后，Windows 不响应文件邀请，手机切到后台，不再手动打开应用。含启动及清理的整轮测试为 307.33 秒，确认等待至少五分钟、没有成功回执、服务已停。ADB 复核无 Trand 活跃通知、局部唤醒锁或传输缓存文件。

- 手机端 Unicode 分段无损拼接及分享草稿清空测试通过。工作区格式检查、Clippy、CLI 帮助与版本检查通过，Rust 测试 23 项通过、2 项忽略。联测结束后移除临时测试包，保留主应用。

### 复测入口

从仓库根目录运行。使用一台已授权的手机，安装同次构建的 app-debug.apk 和 app-debug-androidTest.apk，确保 adb 在 PATH 中。每个用例会启动测试会话并使用自动生成的文件，不应在个人会话进行中启动。以下 PowerShell 7 示例先构建探针，再用 Windows 无线网卡的实际局域网 IPv4 地址运行。结果在 target/android-<随机标识> 中，只记录过滤掉一次性票据后的状态。锁屏用例需单独运行，完成后解锁手机再继续。

```powershell
cargo build --release --locked -p trand-core --example chat_probe
android\gradlew.bat -p android :app:assembleDebug :app:assembleDebugAndroidTest
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb install -r -t android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
$ip = (Get-NetIPAddress -InterfaceAlias WLAN -AddressFamily IPv4).IPAddress
./scripts/bench-android.ps1 -LocalIP $ip -Modes mixed,text,file,idle -Rounds 3
./scripts/bench-android.ps1 -LocalIP $ip -Modes reject,disconnect -Rounds 1
./scripts/bench-android.ps1 -LocalIP $ip -Modes expire -Background home -Rounds 1
./scripts/bench-android.ps1 -LocalIP $ip -Modes file -Background remove -Rounds 1
./scripts/bench-android.ps1 -LocalIP $ip -Modes delay -Background lock -Rounds 1
```
