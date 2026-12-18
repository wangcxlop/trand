# Trand 的 netdev 补丁

来源为 crates.io 的 `netdev 0.48.1`，原始压缩包 SHA-256 为
`f5d2d03a8549713c9017d647eeb25c7e472c3fdb5ee35da3c2060c1b604b8ae8`。
保留上游 MIT 许可证、README、构建脚本和源码。清单来自 `Cargo.toml.orig`，去掉了未随附的示例入口。

iroh 通过 netwatch 枚举网络接口。Windows 上如果系统邻居表中没有网关的硬件地址，
上游会同步调用 `SendARP`。隧道接口可能没有可解析的硬件地址，导致每次枚举阻塞数秒。
Trand 只需要接口地址和路由信息。补丁仅修改 `src/os/windows/interface.rs`，
移除主动 ARP 回退，保留邻居表查询和网关 IP。缓存未命中时沿用上游已有的全零硬件地址表示。

上游支持被动枚举后，删除工作区的 Cargo 补丁和本目录，更新锁文件，
按传输验证文档在带隧道接口的 Windows 上复测绑定及双向收发。
