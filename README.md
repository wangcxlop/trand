# Trand

Trand 是一个面向 Android、macOS 和 Windows 的轻量文件传输项目。目标是同网优先直连，跨网时在可用条件下走加密中继。发送与接收由设备完成，中继转发密文。

Android、Windows 和 macOS 支持局域网一对一临时会话。原有 CLI 继续支持单文件收发。两种入口均使用加密 QUIC 直连，文件校验 BLAKE3 后保存到指定的新文件。

## 临时会话

桌面端运行 `cargo run --release --locked -p trand-desktop`。Windows 可直接打开构建后的 `target/release/trand-desktop.exe`。macOS 可运行 `sh scripts/build-macos-app.sh` 生成供本机使用的 `target/release/Trand.app`。三端打开 Trand 的「附近设备」页面后，会向局域网公布昵称和平台。请使用适合公开的昵称。

1. 选择附近的设备，点击「连接」。如果列表为空，在一端选择「我的二维码」，用另一端的 Trand 扫码。没有摄像头时可以复制配对码，通过可信渠道私发给对方并粘贴。配对码包含地址和凭证，五分钟内有效，仅供本次连接。
2. 首次配对时核对两台设备上的四位数字，一致才在两端同意。双方都勾选「记住此设备」后，下次点选即可接通。在「可信设备」里忘记对方可恢复人工确认。接通后收文件仍需确认。
3. 输入文字，Enter 换行，Ctrl+Enter 或 macOS 的 ⌘+Enter 发送。单条非空文字最多 64 KiB（按 UTF-8 字节计）。「已送达」表示对端程序已解码并回执。点击消息旁的「复制」可复制原文。
4. 点击「选择文件」可单选或多选。单个文件由对方选择「另存为」，批量发送时对方可勾选部分文件并选择一个目录。请求五分钟后过期。等待接收和传输期间均可继续聊天。
5. 点击「结束会话」或关闭窗口。应用仅在内存中展示最近 200 条记录，未处理的文件请求优先保留。结束时清空本端消息、草稿和请求，对端检测到断开后同样清空。已保存的文件、系统剪贴板和他人自行保留的副本不受影响。

桌面端可把单个或多个普通文件拖入窗口，也可点击「选择文件」，两种方式都会先加入本地待发送列表。列表可追加、移除或清空；连接前也可准备文件，连接成功后点击「发送文件」才会通知当前设备，对方仍需确认接收。文件夹暂不支持，重复文件和无效项目会提示。结束会话或连接断开时清空待发送列表，原文件不受影响。

每个窗口一次连接一台设备。暂不提供群聊、离线投递、账号同步或聊天历史。配对码 `trand-pair1-`、原版会话邀请 `trand-chat1-` 与 CLI 两类文件票据用途不同。原版邀请仍可手动使用，持有者可直接加入，请仅私发给信任的人。

局域网可能限制广播和组播。已记住的设备会尝试向上次验证过的局域网地址定向查询，地址变化后可能需要重新扫码。直连超时时自动尝试反向连接。如果校园网阻止设备间通信，请将双方接入同一可互通的热点。

发现使用 socket2 和 Tokio UDP，serde_json 序列化昵称、可信凭证和上次地址。Windows 用 windows-sys 调用 DPAPI，macOS 用 security-framework 访问钥匙串，Android 用 Keystore 保护凭证。桌面端使用 eframe/egui、rfd、anyhow 和 tempfile 处理界面、文件选择、错误和临时文件。qrcode 生成二维码，nokhwa 采集相机画面，image 和 rqrr 处理图像和解码。Android 使用 JourneyApps ZXing 生成和扫描二维码。

## 批量传输

连接后双方在后台交换批量传输能力。旧版仍可聊天和单文件收发。若提示未检测到批量支持，请稍后重试或升级对方应用。CLI 保持单文件收发。

- 每批最多 1024 项，清单上限约 1 MiB。清单只包含文件名、可用的大小和批次标识，选中项按清单内序号识别。Android 可先发送大小未知的项目，轮到它时再准备缓存。总大小明确后显示百分比，速度可用时估算剩余时间。
- 一次确认只适用于当前勾选项。桌面自动添加 (1)、(2) 等后缀，Android 使用系统文档提供程序实际创建的名称。请为 Android 缓存和最终文件留足空间。
- 点击顶部任务入口或聊天卡片打开详情。桌面端显示侧栏，手机端显示底部面板。双方均可取消排队或传输中的单个文件，取消整批需确认。进入最终保存的文件会完成保存，已保存文件保留。
- 单个文件发生临时传输错误时最多自动重试两次，失败不阻塞后续任务。批次结束后可在当前会话重试失败项。未选和取消项不会重试。重试从文件开头重新传输，断线后需要重新发送。
- 进度按字节统计，达到 100% 后仍可能在校验或保存。发送端收到匹配的 BLAKE3 保存回执才记为已保存。

## Android 调试版

支持 Android 8.0 以上 ARM64 手机。打开系统分享菜单，选择 Trand 可带入一段文字、单个或多个文件，连接后由你点击发送。在应用内也可通过系统文件选择器多选文件。长消息默认折叠，点「查看全文」可分段阅读，点「复制」始终复制完整原文。

发送文件后或选好接收位置后，可以切换应用或锁屏。允许通知可查看任务进度。发送方等待对方接收的时间最长为五分钟。传输期间用返回手势会退到后台，重新打开可查看原会话。点「结束会话」会先确认是否取消未完成的传输。没有传输任务时返回会清空会话。

从最近任务划掉 Trand 后，应用会尝试传完已有任务再清空会话。系统强制停止进程、设备深度休眠或网络断开仍可能导致传输中止。中断后需重新发送，不支持断点续传。

如果锁屏后等待对方接收时发生超时，请检查系统对 Trand 的后台活动限制。例如，实测 OPPO Find X9 在「智能模式」下会暂停等待中的任务。在应用信息 → 电池使用中为 Trand 单独选择「允许后台活动」后，锁屏延迟接收测试通过。这可能增加耗电，应用不会自动更改此设置。

文件经应用私有缓存流式中转，发送前先读取所选内容，接收时先校验再写入系统文档。确保缓存及目标位置空间充足。文件操作结束后移除缓存，异常退出时在下次启动清理。若传输中断或文档提供程序写入失败，系统选定的位置可能留下空文件或部分内容。仅在保存成功并收到回执后才会显示「对方已保存」。

开发机需要 JDK 17、Android SDK 35、Build Tools 35.0.0、NDK 27.2.12479018、Platform Tools 和 Rust stable。设置 `JAVA_HOME`、`ANDROID_HOME` 并将 adb 和 cargo 放入 PATH。Windows 从仓库根目录执行以下命令，macOS 将 gradlew.bat 改为 `sh android/gradlew`。

```powershell
rustup target add aarch64-linux-android
android\gradlew.bat -p android :app:assembleDebug
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

Gradle 自动编译并打包 Rust 动态库。新增 JNI 和 ndk-context 负责 JVM 通信及 Android 网络环境初始化，serde_json 用于进程内命令和事件。Kotlin 用 Compose Material 3 渲染界面，Activity 处理系统选择器，应用内的 ChatModel 管理会话和流式读写。前台服务仅在有文件任务时运行，使用带限时的局部唤醒锁维持处理器工作，结束后释放。AndroidX Test 仅用于真机测试。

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
