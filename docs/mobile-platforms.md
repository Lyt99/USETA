# Tauri 移动端与动态插件评估

记录日期：2026-11-25。范围：Tauri 2、Android、iOS；本项目移动端及其安全边界均未实测。以下将官方能力、商店条款和本项目判断分开。商店规则会变，实际可否发布需结合当时实现、地区和商店审核结果确认。

## Tauri 的移动端支持

Tauri 2 官方支持 Android 和 iOS 项目。应用由 Web 前端和 Rust 后端构成，并可通过 Kotlin/Java 或 Swift 实现平台插件；这给共享代码提供路径，不等于桌面版原样迁移。[Tauri 移动开发](https://v2.tauri.app/develop/#developing-your-mobile-application)、[移动插件开发](https://v2.tauri.app/develop/plugins/develop-mobile/)

| 方面 | Android | iOS |
| --- | --- | --- |
| 产物 | Tauri 支持 APK 与 AAB；官方文档给出的最低版本为 Android 7/API 24，具体项目和商店 target SDK 要另行确定。[1] | Tauri 提供 iOS 构建路径；开发者需要 macOS 和 Xcode，安装到设备及分发需适当签名/配置。[2] |
| 系统 UI | Android WebView，行为和系统组件版本需测试。 | WKWebView；UI 及安全行为需在 iOS 真机测试。 |
| 数据与通知 | Tauri 官方 SQL 和通知插件都列为支持，但具体功能、权限和后台保障需验证。[3][4] | 同左；系统本地通知可预先登记，由系统在应用未运行时投递，前提是获得授权且满足系统条件。[5] |
| 桌面 sidecar | Tauri shell 插件在移动端仅支持打开 URL；桌面启动子进程的方案无法直接沿用。[6] | 同左；不能假设桌面 sidecar、进程模型和打包方式可复用。[6] |
| 应用更新 | Tauri updater 插件不支持移动端；商店发行需要遵守商店更新规则。[7] | Tauri updater 插件不支持移动端；上架包的更新走适用的 Apple 分发流程。[7] |
| 开发和分发条件 | 构建者需要 Android SDK/NDK 等；Google Play 分发需开发者账号和签名。[1][8] | 构建者需要 Mac/Xcode；App Store 分发需 Apple Developer Program、签名及审核。[2] |

构建工具和开发者账号属于产品开发/分发方的条件，普通用户安装应用不需要安装这些工具。不同平台的前端、领域逻辑和接口契约可以争取共用；插件执行器、权限、后台及分发仍需按平台实现并验证。

## 我们的动态插件是否能在 iOS 上发布？

**结论：当前不能承诺；需要针对具体实现取得 Apple 的审核判断。** 产品目标包含用户驱动的新代码与工作流，应把这是发布风险提前暴露，而不是等桌面版做完再假设 iOS 可用。

### 先区分三件事

1. **开发时热重载**：Tauri 开发命令可监听源码变化，使用开发服务器并在开发设备上刷新/重建；这服务于开发，不等于上架后给普通用户执行新代码。[9]
2. **运行时启停预置插件**：应用在提交审核的包内带有插件，用户或 Agent 注册、启用、停用它们。技术上可按自己的生命周期设计，商店审核还要能看到应用的功能及其具体使用方式；这是风险相对较低的候选，不保证通过审核。[10]
3. **安装后产生或下载 JS/TS 插件**：AI 根据用户请求生成新的页面或业务代码，应用在运行时加载执行，以新增/改变功能。这是本产品真正的自进化目标，技术上需要适配移动执行环境，分发上还需单独审查。

### 官方条款的张力

- Apple [App Review Guidelines 2.5.2](https://developer.apple.com/app-store/review/guidelines/#software-requirements)要求应用自包含，限制下载、安装或**执行**引入或改变应用功能的代码。是否由 Agent 在本地生成、通过服务获取，不能仅凭来源就认定规避该条款。
- 同一指南 [4.7](https://developer.apple.com/app-store/review/guidelines/#third-party-software) 允许应用在满足条件时提供未嵌入二进制的特定软件，包括 HTML5/JavaScript mini apps、chatbots 和 plug-ins；是否涵盖本产品中个人用户由 AI 按需生成的插件，须由 Apple 结合具体实现判断。
- **如果适用 4.7**，还需满足 4.7.1–4.7.5：其中 4.7.2 要求在将原生平台 API 或技术开放给此类软件前取得 Apple 事先许可；4.7.3 要求向个别软件共享数据或隐私权限时逐一获得用户明确同意，具体授权粒度需向 Apple 确认。4.7.1 还涉及隐私、内容过滤/报告/屏蔽和支付等，4.7.4 要求软件索引及 universal links，4.7.5 涉及年龄识别和限制。自定义任务 API 是否属于 4.7.2 的原生平台 API/技术，不能自行断言。[10]
- 应用内置 QuickJS/JavaScriptCore、使用 WebView、获得用户授权，或将源码存到本地，都不能单凭技术形式推断审核结果。Apple [JavaScriptCore](https://developer.apple.com/documentation/javascriptcore) 提供应用内执行 JS 的技术能力；商店合规是另一问题。

### 待评审路径

- **完整动态插件路线**：保留 AI 生成 JS/TS 和新界面，通过审核前必须先向 Apple 提交具体的插件生命周期、能力桥、授权、索引和内容治理设计，明确 2.5.2 与 4.7 的适用方式。当前没有 Apple 的书面结论或审核记录。
- **预置插件 + 数据驱动配置路线**：插件实现随包审核，用户通过配置、声明式规则和已包含的能力调整应用。可能降低动态代码带来的审核风险，但表达力有边界，且任何具体方案仍须审核；这不是对用户原始“生成新代码”目标的等价实现。
- **服务端执行路线**：在用户授权的数据范围内将生成代码放到受隔离服务端执行，移动端显示结果。引入账号、云成本、联网和数据驻留取舍；商店审核及插件归类仍需判断，不能把远程执行描述为保证过审的绕行方案。

在 Apple 确认前，iOS 的最终扩展方式保持开放；不能静默承诺 iOS 与桌面动态代码能力完全一致，也不能单方面删减用户想要的能力。

## Android 的动态代码与隔离

Google Play 的[设备与网络滥用政策](https://support.google.com/googleplay/android-developer/answer/16559646?hl=en)限制从 Play 之外下载 dex、JAR、`.so` 等可执行代码；明确为通过虚拟机或解释器间接访问 Android API 的代码（例如 WebView JavaScript）列出例外。但运行时加载的解释型代码仍须满足 Play 其他政策；把未经验证的网页接上原生 JavaScript bridge 也在其风险示例中。[11]

因此 Android 的用户生成 JS 路线**有可评估的政策空间，仍需真实安全测试和商店审核**；从这个例外不能推断所有动态下载代码或所有原生能力都被允许。将代码保存在应用私有目录、受限授权和完整性校验是工程候选，不替代隔离或审核。[12]

本次 Windows 原型的 AppContainer/Job Object 无法移植到 Android。可研究 [Android `isolatedProcess` Service](https://developer.android.com/guide/topics/manifest/service-element#isolated)，其运行在独立受限进程、通过 Service 接口通信；要自行设计 Binder/IPC、插件身份、能力代理、内存与超时、故障恢复，并在真机对抗验证。它不是 Tauri 官方自动提供的插件沙箱。iOS 不支持照搬这套 Windows 或 Android 进程隔离；JavaScriptCore 上下文也需要单独验证资源限制和宿主权限边界。

## 后台任务与提醒

- **预先安排直接通知**：iOS 的 `UNUserNotificationCenter` 可以让系统在应用未运行时按请求投递本地通知；具体受权限、设备状态等约束。[5] Tauri 官方通知 API 提供移动端调度，但调用、重复模式和取消需逐平台测试；其文档标记 Android 的月/年重复为近似间隔，iOS 重复时间至少一分钟。[13]
- **定时唤醒 Agent**：与通知是不同能力。iOS 的 `BGAppRefreshTask`/`BGProcessingTask` 由系统决定调度时间，不能保证某个时刻启动 Agent。[14] Android 可用 WorkManager 处理可延迟后台任务；精确定时涉及 AlarmManager、权限和系统限制。[15]
- Android 13 及以上发送非豁免通知要申请 `POST_NOTIFICATIONS`；系统限制、设备重启、强制停止、权限撤销及时区变化都需要单独验收。[16]

Windows 已完成的部分进程验证和 Tauri 原型启动受阻情况记录在 [security-validation.md](security-validation.md)，不能作为移动端验证。

## 来源

1. [Tauri Android 打包、API 版本与发布](https://v2.tauri.app/distribute/google-play/)
2. [Tauri App Store 构建与分发](https://v2.tauri.app/distribute/app-store/)
3. [Tauri SQL 插件支持平台](https://v2.tauri.app/plugin/sql/)
4. [Tauri 通知插件支持平台](https://v2.tauri.app/plugin/notification/)
5. [Apple 本地通知调度](https://developer.apple.com/documentation/usernotifications/scheduling-a-notification-locally-from-your-app)
6. [Tauri shell 移动端支持范围](https://v2.tauri.app/plugin/shell/)
7. [Tauri updater 支持平台](https://v2.tauri.app/plugin/updater/)
8. [Tauri 开发环境要求](https://v2.tauri.app/start/prerequisites/)
9. [Tauri 移动开发与开发服务器](https://v2.tauri.app/develop/#developing-your-mobile-application)
10. [Apple App Review Guidelines（2.5.2、2.5.19、4.7）](https://developer.apple.com/app-store/review/guidelines/)
11. [Google Play 设备与网络滥用政策](https://support.google.com/googleplay/android-developer/answer/16559646?hl=en)
12. [Android 动态代码加载的风险](https://developer.android.com/privacy-and-security/risks/dynamic-code-loading)
13. [Tauri Notification Schedule API](https://v2.tauri.app/reference/javascript/notification/#schedule)
14. [Apple 后台任务策略](https://developer.apple.com/documentation/backgroundtasks/choosing-background-strategies-for-your-app)
15. [Android 后台工作及闹钟](https://developer.android.com/develop/background-work/background-tasks)
16. [Android 通知权限](https://developer.android.com/develop/ui/views/notifications/notification-permission)
