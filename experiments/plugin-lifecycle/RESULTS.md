# JS 插件生命周期原型

2026-11-25，Windows 10 x64，Rust 1.98.1、rquickjs 0.14.0。运行：

```text
cd experiments/plugin-lifecycle
cargo run --offline
```

实际输出：

```text
PASS: changed view and event behavior while process remained running
PASS: host-owned registrations replaced and prior JS context dropped
PASS: invalid candidate left active version and tasks intact
PASS: persisted tasks and active version were restored in a fresh host
LIMIT: this proves JS lifecycle only, not a sandbox, real UI, or cross-process restart
```

同一进程中加载两个不同 JS 上下文：第二版计算按项目分组的数据并在任务事件上生成后续任务。宿主替换注册表、丢弃旧上下文；无效候选不替换活动版本。数据和版本写入临时文件，再由新的宿主对象恢复。

**边界**：没有实际 Tauri 页面、定时器/异步资源、OS 隔离、权限代理、跨进程重启或 SQLite 事务。数据恢复测试使用同一进程中的新宿主对象；不能声称已验证应用重启或完整沙箱。Tauri 原型的系统策略阻塞及安全原型结果见 [security-validation.md](../../docs/security-validation.md)。
