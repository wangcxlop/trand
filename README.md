# Trand

Trand 是一个面向 Android、macOS 和 Windows 的轻量文件传输项目。目标是同网优先直连，跨网时在可用条件下走加密中继。发送与接收由设备完成，中继转发密文。

当前 CLI 支持同一局域网内的单文件收发。任一端都可以生成五分钟内有效的一次性票据，另一端主动发起加密 QUIC 连接。接收端校验 BLAKE3 后保存到指定的新文件。

## 开发环境

| 平台 | 环境 |
| --- | --- |
| Windows | Git、rustup、Visual Studio Build Tools 的 MSVC C++ 工具和 Windows SDK |
| macOS | Git、rustup、Xcode Command Line Tools |
| Android | Android Studio、SDK、NDK、`adb`、ARM64 真机和 Rust 的 `aarch64-linux-android` 目标。开发 Android 客户端时再配置。 |

工作区通过 `rust-toolchain.toml` 选择 Rust stable、rustfmt 和 Clippy。

```sh
cargo build --release --workspace --locked
cargo run --locked -p trand-cli -- --help
cargo run --locked -p trand-cli -- --version
```

## 局域网收发

### Windows 发往 Mac（推荐）

在 Mac 仓库根目录运行下列命令，保持终端打开。收件目录须已存在，目标文件须为新文件。

```sh
./target/release/trand receive --listen --out ./received.zip
```

将输出中 `ticket=` 后面以 `trand2-` 开头的完整值私下交给发送方。持票者可向指定路径发送一个文件。在 Windows 仓库根目录运行以下 PowerShell 命令，按提示粘贴票据。

```powershell
$ticket = Read-Host '粘贴接收票据'
.\target\release\trand.exe send .\example.zip --to $ticket
```

Windows 主动连接 Mac，无需为 Windows 开放入站端口。此模式要求两端均支持接收票据。程序不会修改防火墙。若连接超时，请确认接收端允许局域网 UDP 入站。双方均无法接受入站连接时，当前版本无法直连。

### 发送方出票（兼容原版，适合 Mac 发往 Windows）

在发送端运行 `send`，将 `ticket=` 后以 `trand1-` 开头的值私下交给接收方，作为 `receive` 的第一个参数。以下命令假设可直接运行 `trand`，请替换示例 IP。

```sh
trand send ./example.zip --bind 192.168.1.20
trand receive "$TICKET" --out ./received.zip --bind 192.168.1.21
```

两个命令分别在各自设备上运行。多网卡或启用 VPN 时，可用 `--bind` 指定本机实际连接对方的接口地址。收件目录须已存在。

## 开发顺序

1. 在 Windows 和 Mac mini 上用 Sendme 建立基线，再测试 Trand。Tokio、iroh/QUIC 和 BLAKE3 的收发逻辑位于 `crates/trand-core`。
2. 桌面联测通过后加入 Android 客户端、系统文件选择和分享。界面优先试验 Slint，Android 平台接口使用 Kotlin。
3. 加入自动发现、断点续传和跨网络中继。用断网、Clash TUN 和不同网络的实测结果评估可达性和延迟。

验证步骤和记录字段见 [传输验证](docs/transfer-validation.md)。

## 参考项目

| 项目 | 用途 |
| --- | --- |
| [LocalSend](https://github.com/localsend/localsend) | 对照同网设备发现、收件确认和吞吐量 |
| [DashBeam](https://github.com/tonyantony300/dashbeam) | 对照 Android 和桌面端的跨网络收发 |
| [Sendme](https://github.com/n0-computer/sendme) | 建立 iroh 文件传输基线，评估 `iroh-blobs` 的续传和磁盘占用 |
