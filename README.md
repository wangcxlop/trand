# Trand

Trand 是一个面向 Android、macOS 和 Windows 的轻量文件传输项目。目标是同网优先直连，跨网时在可用条件下走加密中继。发送与接收由设备完成，中继转发密文。

当前版本是可编译的 Rust 骨架，CLI 提供帮助和版本信息。文件收发是下一个开发里程碑。

## 开发环境

| 平台 | 环境 |
| --- | --- |
| Windows | Git、rustup、Visual Studio Build Tools 的 MSVC C++ 工具和 Windows SDK |
| macOS | Git、rustup、Xcode Command Line Tools |
| Android | Android Studio、SDK、NDK、`adb`、ARM64 真机和 Rust 的 `aarch64-linux-android` 目标。开发 Android 客户端时再配置。 |

工作区通过 `rust-toolchain.toml` 选择 Rust stable、rustfmt 和 Clippy。

```sh
cargo build --workspace --locked
cargo run --locked -p trand-cli -- --help
cargo run --locked -p trand-cli -- --version
```

## 开发顺序

1. 在 Windows 和 Mac mini 上用 Sendme 测基线。用 Tokio、iroh/QUIC 和 BLAKE3 实现局域网 CLI 原型。连接票据携带设备公钥和 IP 端点，设备发现关闭时也可以手动连接。
2. 收发逻辑进入 `crates/trand-core`。验证流式传输，再加入 Android 客户端、系统文件选择和分享。界面优先试验 Slint，Android 平台接口使用 Kotlin。
3. 加入自动发现、断点续传和跨网络中继。用断网、Clash TUN 和不同网络的实测结果评估可达性和延迟。

验证步骤和记录字段见 [传输验证](docs/transfer-validation.md)。

## 参考项目

| 项目 | 用途 |
| --- | --- |
| [LocalSend](https://github.com/localsend/localsend) | 对照同网设备发现、收件确认和吞吐量 |
| [DashBeam](https://github.com/tonyantony300/dashbeam) | 对照 Android 和桌面端的跨网络收发 |
| [Sendme](https://github.com/n0-computer/sendme) | 建立 iroh 文件传输基线，评估 `iroh-blobs` 的续传和磁盘占用 |
