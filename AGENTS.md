# Trand 开发约定

Trand 面向 Android、macOS 和 Windows。首个里程碑是通过 Windows 和 macOS 的 CLI 验证局域网文件传输。

- 将可复用的连接、传输和文件校验放在 Rust 核心。将文件选择、系统分享和生命周期适配放在平台入口。
- 实现收发时使用流式 I/O，并通过大文件测试观察内存占用。新增依赖时说明用途。
- 修改连接或文件传输时，按 [传输验证](docs/transfer-validation.md) 记录实际路径、完整性和性能。
- 提交前运行以下检查。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo run --locked -p trand-cli -- --help
cargo run --locked -p trand-cli -- --version
```
