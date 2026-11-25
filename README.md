# 自进化待办（Windows 实验版）

这是一个本地优先、单用户的 Tauri 2 待办应用。当前交付包含源码与 Windows x64 安装包；本机的管理员策略阻止启动安装程序和桌面程序，所以安装后完整操作尚未验收。**请先在允许该程序运行的 Windows 测试环境中验收，不要用于唯一一份重要数据。** 具体证据、替身和缺口见 [实现与验证状态](docs/implementation-status.md)，产品目标及后续设计见 [产品方案](docs/product.md)。

## 安装与使用

1. 构建产物为 `target/release/bundle/nsis/自进化待办_0.1.0_x64-setup.exe`。安装包未签名；安装时可能出现 Windows 安全提示。Windows 需要 WebView2 Runtime；默认引导安装方式在缺少运行时时需要网络。
2. 打开应用，在「我的任务」新建、编辑、完成或删除任务。任务本地保存；这些操作无需模型账户或网络。
3. 在「改造应用」填写完整的 OpenAI 兼容 Chat Completions URL、模型名及 API 密钥。密钥保存在 Windows 凭据管理器，普通配置保存在本地。可以填写支持该接口的本地模型服务地址；即使本地服务不检查密钥，当前也需要填写一个非空值。使用远端服务需要其账户及可能产生的费用。
4. 在同一页面描述应用行为变更，查看候选、具体配置和权限后主动应用；在版本历史中恢复旧行为。任务内容通过「我的任务」编辑，应用改造通过「改造应用」输入，避免自动猜测意图。模型接收请求文字、已有应用配置和设备时区；不会自动接收任务明细。不要在请求或配置中输入不希望发送给服务商的敏感内容。
5. 「导入日历」选择 `.ics` 文件，同一来源使用同一名称以便去重和更新。导入文件是一次快照，后续变化需要重新导入。提醒在应用运行时直接发起系统通知，不调用 Agent。

应用数据通常位于 `%APPDATA%\app.evolvingtodo.desktop\`；`tasks.sqlite3` 保存任务、配置、版本、工作流和日历状态。密钥不在该数据库。当前没有内置数据备份或恢复界面；如需手工备份，应先退出应用再复制整个数据目录。恢复数据会覆盖备份之后的任务修改；版本回退只切换行为，保留任务数据。

## 当前能力与限制

- 声明式配置支持列表、分组看板、自定义字段与按字段排序；工作流支持完成任务后创建任务。它们在 SQLite 中持久化。
- Agent 可生成同步 JavaScript 插件，申请 `tasks.read`，计算任务顺序并返回由宿主文本、布局和任务卡片组合的自定义 Tab。宿主校验插件输出，独立受限进程负责每次调用，版本切换影响下一次调用。并非通用 JS/TS/TSX 插件平台：暂不支持 TypeScript 编译、任意前端脚本、任意 npm 依赖、任务写入、文件/HTTP 代理或自定义事件工作流。
- ICS 支持的具体边界及重复事件限制见 [实现状态](docs/implementation-status.md)。首次导入只展开过去 30 天到未来一年，窗口外的事件需要之后重新导入。
- 提醒在应用运行期间检查；关闭或休眠时不会准时后台投递，重新运行或恢复时最多补查最近七天的最近一次计划。通知先记录尝试，再发起系统调用；中断可能显示「结果未知」，失败和未知状态不自动重试，当前没有手动补发按钮。系统可能屏蔽通知，发起投递并不等于用户已看到。
- AppContainer、Job Object 与 QuickJS 共同缩小运行权限，但目前验证范围有限，尤其不能把网页隔离或任意原生漏洞防护视为已完成。

## 开发与打包

Windows 开发机需要 Rust MSVC 工具链、Visual Studio C++ 构建工具、Node.js/npm 和 WebView2。终端用户无需安装这些工具。

```powershell
npm ci
npm --prefix ui ci
npm run prepare:worker:dev
cargo test -p todo-core -p calendar-import -p evolution-store -p model-agent -p reminder-service
cargo test -p plugin-sandbox --test boundaries
cargo test -p evolving-todo -- --test-threads=1
npm run app:dev
# 或打包 Windows NSIS 安装程序
npm run app:build
```

`prepare:worker:dev` 先构建并放置与目标架构匹配的 sidecar，是桌面构建和测试的前置步骤；`app:dev` 和 `app:build` 会自行准备对应 sidecar。当前 Windows x64 构建已成功，实际安装和启动仍需在不受本机策略阻止的环境验证。
