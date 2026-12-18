# Trand

Trand 是一个面向 Android、macOS 和 Windows 的轻量文件传输项目。目标是同网优先直连，跨网时在可用条件下走加密中继。发送与接收由设备完成，中继转发密文。

Android、Windows 和 macOS 支持局域网一对一临时会话。原有 CLI 继续支持单文件收发。两种入口均使用加密 QUIC 直连，文件校验 BLAKE3 后保存到指定的新文件。

## 临时会话

桌面端运行 `cargo run --release --locked -p trand-desktop`。Windows 可直接打开构建后的 `target/release/trand-desktop.exe`。macOS 可运行 `sh scripts/build-macos-app.sh` 生成供本机使用的 `target/release/Trand.app`。Android 端打开 Trand，建议由手机创建会话，Windows 主动加入。

1. 在一台设备上点击「创建会话」，复制邀请并通过可信渠道私发给另一台设备。邀请包含局域网地址和连接凭证，五分钟内首次成功加入后失效。请勿发到群里。
2. 对方粘贴邀请并点击「加入会话」。Windows 公用网络限制入站时，建议让 Mac 创建，Windows 加入。连接成功后任一方均可发送。校园网隔离设备时可尝试同一手机热点。
3. 输入文字，Enter 换行，Ctrl+Enter 或 macOS 的 ⌘+Enter 发送。单条非空文字最多 64 KiB（按 UTF-8 字节计）。「已送达」表示对端程序已解码并回执。点击消息旁的「复制」可复制原文。
4. 点击「选择文件」发出请求。对方选择「另存为」并指定新文件名后才传输，取消保存视为拒收。请求五分钟后过期。等待接收和传输期间均可继续聊天。
5. 点击「结束会话」或关闭窗口。应用仅在内存中展示最近 200 条记录，未处理的文件请求优先保留。结束时清空本端消息、草稿和请求，对端检测到断开后同样清空。已保存的文件、系统剪贴板和他人自行保留的副本不受影响。

每个窗口一次连接一台设备，换人或换设备时重新邀请。暂不提供群聊、离线投递、账号同步或聊天历史。会话邀请 `trand-chat1-` 与 CLI 两类文件票据互不通用。桌面端新增 eframe/egui 绘制窗口和处理剪贴板，rfd 调用系统文件对话框，Tokio 的 sync 功能用于有界事件队列。

## Android 调试版

支持 Android 8.0 以上 ARM64 手机。打开系统分享菜单，选择 Trand 可带入一段文字或单个文件，连接后由你点击发送。在应用内也可通过系统文件选择器打开文件，收到文件时选「另存为」。使用返回键或「结束会话」清空。切换到其他应用时会话保留，进程被系统终止后需重新邀请。大文件传输时建议保持前台。

文件经应用私有缓存流式中转，发送前先读取所选内容，接收时先校验再写入系统文档。确保缓存及目标位置空间充足。文件操作结束后移除缓存，异常退出时在下次启动清理。若传输中断或文档提供程序写入失败，系统选定的位置可能留下空文件或部分内容。仅在保存成功并收到回执后才会显示「对方已保存」。

开发机需要 JDK 17、Android SDK 35、Build Tools 35.0.0、NDK 27.2.12479018、Platform Tools 和 Rust stable。设置 `JAVA_HOME`、`ANDROID_HOME` 并将 adb 和 cargo 放入 PATH。Windows 从仓库根目录执行以下命令，macOS 将 gradlew.bat 改为 `sh android/gradlew`。

```powershell
rustup target add aarch64-linux-android
android\gradlew.bat -p android :app:assembleDebug
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

Gradle 自动编译并打包 Rust 动态库。新增 JNI 和 ndk-context 负责 JVM 通信及 Android 网络环境初始化，serde_json 用于进程内命令和事件。Kotlin 用 Compose Material 3 渲染界面，Activity、ViewModel 和协程管理系统选择器、生命周期和流式读写。AndroidX Test 仅用于真机测试。

## 开发环境

| 平台 | 环境 |
| --- | --- |
| Windows | Git、rustup、Visual Studio Build Tools 的 MSVC C++ 工具和 Windows SDK |
| macOS | Git、rustup、Xcode Command Line Tools |
| Android | 见上方调试版说明。可用 Android Studio 打开 android 目录。 |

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
2. Android 客户端通过 Kotlin 和 Jetpack Compose 提供系统文件选择和分享，通过 JNI 调用 Rust 会话核心。
3. 加入自动发现、断点续传和跨网络中继。用断网、Clash TUN 和不同网络的实测结果评估可达性和延迟。

验证步骤和记录字段见 [传输验证](docs/transfer-validation.md)。

## 参考项目

| 项目 | 用途 |
| --- | --- |
| [LocalSend](https://github.com/localsend/localsend) | 对照同网设备发现、收件确认和吞吐量 |
| [DashBeam](https://github.com/tonyantony300/dashbeam) | 对照 Android 和桌面端的跨网络收发 |
| [Sendme](https://github.com/n0-computer/sendme) | 建立 iroh 文件传输基线，评估 `iroh-blobs` 的续传和磁盘占用 |
