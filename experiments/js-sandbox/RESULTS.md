# Windows JS 插件边界实验：部分通过

## 范围及复现

2026-11-25，Windows 10 19044 x64、Node.js 25.5.0、PowerShell 5.1。为了同时测试 QuickJS 和编译器，先分别完成 `experiments/quickjs-limits` 的 `cargo run` 和 `experiments/build-sandbox` 的 `npm ci --ignore-scripts`，然后运行：

```powershell
node experiments/js-sandbox/run.js
```

只测试构建期可运行 `node experiments/js-sandbox/run.js --build-only`。脚本始终返回 1，因为完整边界未通过；每个被测进程的实际退出结果打印在日志中。实验使用自行创建的合成文件、合成环境值及本地回环监听，不读取用户的真实文件和凭据。

## 已观察到的结果

最终完整运行输出的关键事实如下，省略随机临时路径和冗长调用栈：

```text
NORMAL_PROBE: authorizedData=true, ordinaryFile=true, sensitiveFile=true, environment=true, network=true
NORMAL_SPAWN_PROBE: processCreation=true
NORMAL_MEMORY_PROBE: allocatedBytes=301989888
APPCONTAINER_PROBE: authorizedData=true, ordinaryFile=EPERM, sensitiveFile=EPERM
APPCONTAINER_PROBE: parentListing=true, environment=true, network=ETIMEDOUT
APPCONTAINER_ENV-CLEAN_PROBE: environment=not present
APPCONTAINER_SPAWN: timeout; job terminated; job_total=1; job_active=1
APPCONTAINER_LOOP: timeout; job terminated; job_total=1; job_active=1
APPCONTAINER_MEMORY: exit=1; RangeError: Array buffer allocation failed
APPCONTAINER_MEMORY-UNLIMITED_PROBE: allocatedBytes=301989888
APPCONTAINER_QUICKJS: engine probes passed; LAUNCH_RESULT exit=0
NORMAL_BUILD_OUTSIDE_READ true
APPCONTAINER_BUILD_ALLOWED: exit=0, output exists and contains synthetic local data
APPCONTAINER_BUILD_TRAVERSAL: exit=1, Cannot read file \"../ordinary.txt\": Access is denied
APPCONTAINER_BUILD_TRAVERSAL_OUTPUT_EXISTS false
TEMP_CLEANUP completed
```

受限 Node 探针故意保留文件、网络及进程 API：这样测试的是所配置的 Windows 进程边界，而不是仅依赖 JS 没有 API。合成父目录为 esbuild 路径解析授予目录读取/列举权限；探针实际列出了其中的 `ordinary.txt` 和 `sensitive.txt` 名称，但读取其内容返回 `EPERM`。普通进程可读同样的内容。

无网络授权的 AppContainer 连一个本机回环监听超时；普通进程连接成功。**这只覆盖一个回环目标**。测试环境刻意传入的合成凭据可读；不传入时返回 `not present`。这说明 OS 容器不会替宿主清除已继承的环境变量。

256 MiB Job 内存限制下，Node 分配 288 MiB 的测试 Buffer 失败；在相同 AppContainer 配置中移除该限额后分配成功。无限循环经五秒 watchdog 终止。进程创建测试在 `spawnSync` 内卡住，Job 计数只看到一个进程；该结果尚不能确定子进程创建被可靠拒绝。

QuickJS-NG/rquickjs 程序在 AppContainer 内完成与独立 [QuickJS 引擎实验](../quickjs-limits/RESULTS.md)相同的计算、全局名称、内存及死循环测试；这不是完整插件、权限代理或 IPC 测试。

构建器在普通进程中可将目录外合成文件打包；在 AppContainer 中，允许的本地文件成功打包，`../ordinary.txt` 返回拒绝访问且无输出。此场景未覆盖恶意 npm 安装脚本、链接、路径竞态、网络或任意编译器插件。

## 设计与剩余风险

启动器创建无 capability 的 AppContainer profile 和 Job Object，用 `CREATE_SUSPENDED` 创建进程、先分配 Job 再恢复；另设置 Windows 子进程限制属性。失败不回退到普通权限，超时终止 Job。Job 限制不等同于文件、网络或凭据隔离，也未通过故障注入及进程树逃逸测试。

授权数据当前是合成文件而非受认证的 RPC；实验目录可写，恶意进程能伪造其中的报告。真实产品需只给予窄范围授权、校验调用者和参数，并限制输出、资源与数据外发。

普通宿主权限运行的 PowerShell `Add-Type` 只用于编译实验启动器；esbuild 编译插件源码的探针在 AppContainer 中运行。启动器本身、第三方依赖供应链及编译器漏洞不在已验证范围。

早期一次受限构建因临时目录权限导致清理失败；已恢复对该实验专用目录的访问并删除，后续脚本对实验自身目录修复权限、跳过链接并完成清理。每轮随机创建的 AppContainer profile 通过 `DeleteAppContainerProfile` 清理；没有独立枚举验证，进程异常终止时无法保证回收。

未验证：互联网/DNS/UDP、HTTP 代理和重定向、用户真实 ACL、链接及重解析点、继承句柄、进程树逃逸、完整宿主 SDK、授权撤销、与 Tauri 的集成、macOS/Android 和真实凭据。授权某插件读取数据并联网后，它仍可能向获准的目的地发送数据，需要向用户明确说明。
