# QuickJS-NG 引擎层验证

日期：2026-11-25；Windows 10 x64；Rust 1.98.1 MSVC；rquickjs 0.14.0 默认 std 特性，未启用 `rust-alloc`/`allocator`。rquickjs 使用的是 QuickJS-NG 分支。

运行：`cd experiments/quickjs-limits && cargo run`。

实际输出：

```text
PASS: ordinary JS and the explicitly supplied host function worked
PASS: Node/process/network globals were absent in this QuickJS context
PASS: the tested host-function constructor probe could not obtain process
PASS: 64 MiB allocation rejected with 4 MiB runtime limit: InternalError: out of memory
PASS: infinite JS loop interrupted after 100 ms
RESULT: engine-level restrictions only; OS isolation and broker access remain untested
```

这个测试验证了普通 JS 和显式提供的函数可运行；在本实验 `Context::full` 配置下，`process`、`require`、`fetch`、`os`、`std` 全局名称不存在；所测试的 host 函数构造器载荷无法取得 `process`；4 MiB JS 运行时限额拒绝 64 MiB 的 ArrayBuffer，无限循环经中断回调停止。

限制：这是普通用户权限的同进程实验，只覆盖上述配置和载荷，未检验引擎漏洞、任意 host 回调、模块 loader、恶意构造、IPC、系统级文件和网络隔离，也未证明整个进程内存或被阻塞的宿主调用有界。rquickjs 文档明确指出启用自定义 allocator（含 rust-alloc）会使 `set_memory_limit` 失效；启用特性后必须重新验证。其官方平台列表将 Windows MSVC 标为实验性，需进一步评估。
