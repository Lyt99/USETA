# Windows Tauri/WebView2 隔离实验

## 本次实际结果

在 `experiments/webview-sandbox` 执行 `cargo run --offline` 时，离线缓存缺少 Tauri，依赖解析失败。随后通过公开 registry 获取依赖，并在构建脚本中生成临时图标后执行 `cargo run`：

```text
Finished `dev` profile [unoptimized + debuginfo]
Running `target\debug\webview-sandbox-experiment.exe`
error: could not execute process `target\debug\webview-sandbox-experiment.exe` (never executed)
Caused by: 管理员用策略规则 %2 限制了对 %1 的访问。 (os error 786)
```

退出码 101。Tauri 2.12.7 已完成编译，但系统阻止启动生成的进程；没有启动窗口、WebView2、插件脚本或回环服务。Windows SDK 将 786 定义为 `ERROR_ACCESS_DISABLED_NO_SAFER_UI_BY_POLICY`；查询 AppLocker 日志未取得匹配事件，具体策略及其来源尚未确认。未修改或绕过阻止 Tauri 程序启动的策略。**下述界面检查均未运行，不得报告通过。**

## 实验设计及硬条件（均未验证）

- 运行 Windows Tauri 2、系统 WebView2、受信宿主页面；不在宿主页面执行不可信插件 JS。插件作为 `srcdoc` iframe，`sandbox="allow-scripts"`，不授予 `allow-same-origin`，目标为消息事件 `origin === "null"` 的不透明 origin。跨 origin 读取和写入宿主临时状态是负对照；同源宿主读取该状态为正对照。并非所有导航、继承 origin 或跨域访问形式都被覆盖。
- Tauri 配置中的宿主 CSP：`default-src 'self'; script-src 'self' 'nonce-plugin-test'; frame-src 'self'; connect-src ipc: http://ipc.localhost http://127.0.0.1:*; img-src 'self'`。插件 iframe 的 meta CSP 为 `default-src 'none'; script-src 'nonce-plugin-test'; connect-src 'none'; img-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'`；实际最终生效的 Tauri 注入 CSP、继承行为和 WebView2 解释均未验证。固定 nonce 仅为自包含实验，不能当作生产安全设计。
- 宿主持有临时状态，通过 `postMessage` 桥提供仅有的 `read_public` 操作。宿主检查当前 iframe 的 `event.source`、不透明 origin、会话 token、消息类型及有限字段；`read_secret` 被拒绝。第二个 iframe 即使获得 token，也不应能冒充当前 iframe。token 不是秘密隔离或完整授权体系；没有验证重放、导航后 WindowProxy 身份变化、消息体大小、畸形数据的全部情况。
- 宿主的 `native_probe` 是 Tauri IPC 正对照，并计数本机命令调用；插件尝试访问 `__TAURI_INTERNALS__.invoke` 和向 `http://ipc.localhost/native_probe` 发起 fetch，预期无法增加命令计数。仅覆盖这些路径，不能证明其他 Tauri IPC 协议、初始化对象、能力配置或本机命令路径无法访问。实际 Tauri IPC 暴露及 capabilities 行为未验证。
- Rust 仅绑定随机端口的 `127.0.0.1` 本机监听器；宿主 fetch 为连通正对照。插件分别尝试回环 fetch、图片和 WebSocket，结合失败事件及服务端连接计数判断；检查不包含其他协议、DNS、导航、表单、WebRTC、service worker、重定向或侧信道。监听器不接触用户数据，不进行外部网络操作。
- iframe 活跃时发送心跳，移除旧 iframe 后测量旧 `WindowProxy` 消息并创建新 iframe；这仅观察短时间内消息停止和替换帧启动，不证明进程、内存、事件监听器或所有资源已完全回收。
- 如果目标系统允许启动并且测试成功，终端会输出 `WEBVIEW_REPORT` JSON，包含各检查结果；通过退出码为 0，失败为 1，25 秒 watchdog 超时退出码为 2。进程退出时窗口及内置回环监听线程一同结束；本次系统阻止启动，未运行这些机制，也没有留下实验服务。

## 明确未验证

事件循环无限循环和界面卡死的隔离及强制终止、CPU/内存上限、本机文件和凭据隔离、全部网络及 IPC 绕过路径、恶意内容对浏览器引擎漏洞的利用、打包安装与构建供应链、操作系统级隔离、其他平台均未验证。普通 iframe、CSP、Tauri 或进程本身不是可据此宣称的 OS 安全沙箱；此实验不能作为激活不可信插件的依据。

### 性能及可恢复性

未运行无限循环、内存压力、宿主响应延迟或强制回收实验，也未测量性能或证明可恢复。根据 [WebView2 进程模型文档](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-model)，共享用户数据目录的 WebView 可共享进程；iframe 的销毁和 DOM/origin 隔离不能自动证明独立 renderer、无限循环可终止或宿主仍可响应。25 秒 watchdog 仅打算终止整个实验进程，不是针对单个恶意插件的资源限制或可恢复性证据。
