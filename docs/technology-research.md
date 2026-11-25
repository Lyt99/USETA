# 独立产品与可演进扩展技术研究

调研日期：2026-11-25。范围：单用户、本地优先，Windows 首版候选，macOS 和 Android 后续；自然语言产生的代码扩展必须可持久化。本文为设计评审，不是已实现能力或安全认证。官方事实与建议/推断分开标示；版本为当日公开 registry 的 `latest` 快照，不承诺选用最新版。

## 结论与建议

**根据用户偏好，当前优先 Tauri 2 + Rust 通用能力宿主 + JS/TS 动态插件 + 轻量 Agent，Electron 和 WebAssembly 保留为比较项。** 首个原型应验证 Tab 与业务插件的运行时启停、资源清理、独立受限执行与版本回退，而不是先假定任何框架已经提供沙箱。Tauri 可为桌面和 Android 提供应用壳；JS 引擎、页面隔离、操作系统沙箱及后台任务都需要单独验证。插件生命周期借鉴 Cordis；是否直接复用 Cordis 尚需验证其依赖链和隔离边界。具体架构见 [产品方案](product.md)。

产品必须以安装包交付，包含运行时、前端、宿主与必要依赖，不能要求用户预装 Node、全局 CLI 或开发工具；模型及网络是否必需由用户所选模式决定。应用内的待办和已批准扩展应保存在用户数据目录，升级应用不覆盖数据；重启恢复扩展，而不是仅保存对话。具体安装、迁移、签名及离线验证尚未执行。

## 证据快照与适配性

| 候选 | 官方能力、版本与维护证据 | 局限及本项目判断 |
| --- | --- | --- |
| [Cordis](https://github.com/cordiverse/cordis) | MIT；[npm latest](https://registry.npmjs.org/cordis/latest) 为 **4.0.0-rc.13**。仓库明确称仍在积极开发、API 不稳定、官方文档建设中。 | TypeScript 组合和插件生命周期框架，不是桌面安装器、产品 UI 或恶意代码沙箱。RC 和快速演化增加维护负担；独立产品仍需自建数据层、安装、更新和安全执行边界。可使用但首版收益须通过原型证明。 |
| [DeepSeek Harness（DSH）](https://github.com/deepseek-ai/deepseek-harness) | 开源 MIT，开发者预览；TypeScript/Node.js、vendored Cordis、React/Vite Web UI，桌面应用采用 Electron。提供 Agent、模型适配、工具、会话、插件和存储能力。[架构](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/architecture.md) | 可研究通过 Tauri sidecar 复用，但需要打包 Node 等运行时。插件与宿主同进程，独立插件安全边界需另建；[DSH 沙箱契约](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/sandbox/sandbox/README.md)侧重文件访问策略，Windows 后端报告部分隔离。 |
| [Electron](https://github.com/electron/electron) | MIT；[npm latest](https://registry.npmjs.org/electron/latest) **45.5.0**；提供 Windows、macOS、Linux 桌面构建。内置 Chromium 和 Node。 | 根据用户偏好不作为首选；不提供 Android 产品壳。包体、内存和安装体验的具体差距未测。 |
| [Tauri](https://github.com/tauri-apps/tauri) | 代码按适用文件 MIT 或 MIT/Apache-2.0；仓库标记 stable、有 CI；[Rust crate](https://crates.io/crates/tauri) **2.12.7**、[JS API](https://registry.npmjs.org/@tauri-apps%2fapi/latest) **2.12.5**，版本分别计算。提供 Windows NSIS/MSI、macOS bundle，使用系统 WebView。 | **首选候选**。Android 壳支持不等于桌面 Agent、插件及沙箱自动可用。[桌面 updater](https://v2.tauri.app/plugin/updater/) 不支持 Android/iOS；还需验证不同平台安装、通知、后台和更新。 |
| [Pi](https://github.com/earendil-works/pi) | MIT；[npm latest](https://registry.npmjs.org/@earendil-works%2fpi-coding-agent/latest) **1.6.0**、Node ≥22.19；提供 TypeScript SDK、RPC、多个模型提供商和工具。 | 可作备选；SDK 运行于 Node/Bun，需要额外运行时或打包 sidecar，默认工具、资源发现和权限需明确收紧。首版优先验证更小的 Rust 模型适配器，避免用户另装 Node。 |

以上维护状态基于仓库与公开版本的当日观察，不是长期维护或安全保证。许可证仅概括核心代码；发行前仍需清点传递依赖、二进制、字体、图标及模型权利，保留必要许可证和声明。

### Cordis 能做什么，不能做什么

[关键源码 `fiber.ts`](https://github.com/cordiverse/cordis/blob/main/packages/core/src/fiber.ts) 有 `PENDING/LOADING/ACTIVE/FAILED/DISPOSED/UNLOADING` 状态，收集 effect 的 disposer，并在销毁时等待相关异步卸载。它提供可组合的注册与清理机制，不证明所有插件正确释放资源，也没有把同进程插件变成低权限代码。[loader 的 README](https://github.com/cordiverse/cordis/blob/main/packages/loader/README.md) 当前仅有标题；不能据此声称已有生产部署、回滚或隔离能力。若选用，应固定版本并实测依赖失效、重复注册、异步清理失败和崩溃恢复。

Pi [扩展文档](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/extensions.md) 则明确：扩展与 Pi 同进程、拥有相同系统权限，可读取提示、文件、凭据和会话；扩展可注册工具、命令、事件，自动发现位置可用 `/reload`。SDK 会话有 `dispose()`、持久化和自定义工具/资源加载器；这些是 Agent 集成能力，不是本产品的安全执行承诺。

DSH 的 [HMR 文档](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/boot/hmr/README.md)描述配置与源码重载，但默认源码观察范围为空；源码监听需配置。它也明确指出某些重新组合中导入或启动失败后，旧版本不会自动恢复。需另建不可变版本、授权、数据迁移与恢复机制，才能满足本产品目标。

## 生命周期、热重载、更新和沙箱不是同一件事

1. **开发热重载**：源码变化后重新加载模块以缩短开发反馈。缓存、旧监听器、未退出进程和迁移数据可能导致状态混杂；只能视为开发便利。
2. **插件生命周期**：注册、初始化、启用、停用、清理及失败处理。清理须可重复，卸载需停止任务并撤销注册；异常和强制退出仍需宿主回收。Cordis 的 disposer 与 Pi session 的 dispose 都是生命周期手段，不自动隔离权限。
3. **生产扩展更新**：候选版本持久保存、校验兼容性、用户审阅/授权、隔离试运行、原子切换、失败回滚、重启恢复；业务数据与扩展版本和迁移要一起管理。热重载不是更新事务，用户批准也不能证明代码无害。
4. **应用更新**：桌面安装包升级和扩展更新是两条不同管线。Tauri 官方 updater 验证签名且只支持桌面；签名证明来自密钥持有者并保护传输完整性，不证明更新无恶意或无漏洞。扩展产生后不应覆盖安装目录；旧应用版本、损坏数据、迁移失败和回滚策略仍需设计。
5. **安全沙箱**：必须有可验证的隔离和最小权限边界，而非同进程模块、JS `vm`、子进程、热重载或用户确认的代名词。普通同用户子进程仍可访问该用户能访问的资源。Node [权限模型](https://nodejs.org/api/permissions.html) 官方明确不是防恶意代码的安全保证；该链接是当前 Node 文档，并非对 Node 25 各权限细节的验证。

## 建议的信任边界与扩展流程

**建议，未验证实现**：本地宿主持有待办数据库和用户界面；Agent 仅通过受控工具读取用户明确选择的上下文、生成候选源码与变更说明。候选源码先写入独立暂存区，展示差异、请求的能力及可能的数据外发；用户批准后才激活。宿主记录扩展标识、版本、源码、配置、权限、状态和迁移信息，并提供停用、回滚、导出与备份。宿主重启后从持久记录恢复已启用版本；扩展不可因更新而无提示扩大权限。崩溃、启动失败、异常循环、迁移中断及旧数据恢复需要可复现验收。

扩展执行应在独立受约束执行环境，并经可审计的窄 RPC 调用访问数据；默认拒绝文件系统、网络、进程、凭据，授权限定动作及数据范围；数据变更和联网可见并可撤销。业务代码候选为 JS 引擎与 Windows AppContainer/Job Object 等机制组合，界面代码候选为独立受限 WebView/页面上下文；需验证资源限制、文件路径/链接、网络、子进程、拒绝服务、宿主 API 越权和密钥窃取。**目前没有证明任何选项能达到以上安全目标；隔离未通过时禁止激活用户生成代码，继续使用受限配置与声明式工作流。** 不能把拥有用户权限的普通 sidecar 当作沙箱。

[Electron 安全指南](https://www.electronjs.org/docs/latest/tutorial/security) 建议 renderer 使用 context isolation、进程沙箱、禁用远程内容的 Node 集成、限制导航并验证 IPC sender；这保护 renderer 边界，不保护拥有本机权限的 main/Node 扩展。[Tauri 安全模型](https://v2.tauri.app/security/) 明确 core 和插件代码拥有完整系统资源，WebView 只能通过暴露的 IPC/capabilities 访问能力；因此不能把 Tauri 插件权限配置描述为任意 Rust 或外置 Node 代码的沙箱。还需控制 CSP、桥接方法及输入验证。

## 平台与产品边界

| 平台 | 取舍和交付验证 |
| --- | --- |
| Windows 首版 | 首选 Tauri，验证 NSIS/MSI、WebView2 与离线安装、用户目录权限、签名/SmartScreen、升级/卸载保留数据，以及受限执行。用户不应自行安装开发环境。Tauri 文档显示离线 WebView2 安装方式会增大安装包；必须测量实际产物。 |
| macOS 后续 | 两者均支持；验证 Apple Silicon/Intel、签名与公证、系统权限、隔离机制、数据目录及升级。不要假设 Windows 安全机制可移植。 |
| Android 后续 | Electron 官方桌面平台列表不含 Android；Tauri 支持 Android WebView，但桌面 updater 不支持 Android。需单独验证应用商店政策、动态代码、系统沙箱、后台任务、模型运行和数据迁移；Pi Node/Bun SDK 与桌面 sidecar 不是即插即用的移动方案。可考虑移动端先使用独立协议客户端，实际功能范围须产品决定。 |

## 模型费用与本地/服务端边界

本地优先指待办、已批准扩展、设置与备份默认由本机拥有；**不等于模型必然本地推理**。本地模型可以避免云 API token 费用，但需设备算力、下载/存储和模型许可，代码质量及延迟未测；云模型会把用户选中的提示、上下文和工具结果发给提供商，受其数据处理、保留条款、区域及计费约束。应让用户选择提供商和数据发送范围，敏感内容默认不发送，提供用量/预算提示；不可把 API key 硬编码在安装包或暴露给扩展。OS 凭据库与权限隔离效果待验证。

[OpenAI 官方 API 价格](https://developers.openai.com/api/docs/pricing) 当日示例：`gpt-6.1-terra` 标准、短上下文每百万输入 token **$1**、输出 **$5**；假设一次任务总计 100,000 未缓存输入和 20,000 输出，纯文本约 **$0.20**，不含其他服务、税费、重试及长上下文，实际按各请求 token 计费且价格会变。多轮 Agent 会重复发送上下文；缓存、模型、工具和重试均影响总额。用户自带 API key 时由用户向服务商付费；如果由产品提供商代付，则需要服务端密钥保护、配额、计费与风控，不能把共享密钥放到本地客户端。产品更新可以使用静态文件托管，不必要求业务后端；同步、多设备账号及云代理若引入则另设隐私和运行成本。API 订阅与消费类聊天订阅不能默认互通，具体以提供商条款为准。

## 评审后需要验证的假设与验收

- 在 Windows 构建并安装 Tauri 候选，确认终端用户无需额外开发依赖；测安装/运行体积、启动时间、运行内存、断网安装和启动、卸载后的数据行为，以及已安装应用的实际通知。若另行评估 Pi，需验证其运行时与 sidecar 打包兼容。
- 用同一自然语言需求生成扩展，审阅并激活；重启、升级宿主、停用、恢复旧版本、故障中断和数据库迁移后，验证代码和待办仍一致。比较 Cordis disposer 与自有最小生命周期管理的复杂度，不以热重载冒充生产更新。
- 先列明确切攻击者能力及资产，再验证扩展无法读取宿主凭据/任意文件、无法未授权联网或创建进程，能终止超时与资源滥用；验证 IPC 身份、路径遍历/链接与失效授权。任何缺失或失败都阻止宣称隔离有效。
- 比较本地/云模型质量、延迟、实际 token 和预算，验证默认数据不外发、断网时待办与已安装扩展仍可用；无模型时生成新扩展的能力可明确不可用。
- 对 macOS/Android 单独测试构建、权限、更新与分发政策；现阶段没有跨平台实测，不承诺动态代码或安全机制可移植。
