# Node.js VM 上下文对照实验

日期：2026-11-25；Windows 10 x64；Node.js 25.5.0。

运行 `node experiments/js-vm-probe/probe.cjs`，实际输出：

```text
PASS: an exposed host function let the VM reach the enclosing Node process
RESULT: node:vm contexts are not a security boundary
```

实验在 `vm.runInNewContext` 中仅暴露一个宿主创建的普通函数；构造器链让脚本得到宿主 `process` 并读取该进程 PID。使用的是本进程内的合成测试，没有读取文件或真实凭据。

这证明该种常见宿主对象暴露方式可以越过 JS 上下文，并不表明每一种具体上下文配置都能使用同样的载荷。Node 官方明确警告 [`node:vm` 不是安全机制](https://nodejs.org/api/vm.html)。这不涉及 QuickJS 本身，也未验证进程级或操作系统级沙箱。
