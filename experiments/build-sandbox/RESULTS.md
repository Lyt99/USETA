# 构建阶段文件读取原型

日期：2026-11-25；平台：Windows 10 x64，Node.js 25.5.0，esbuild 0.28.2。此原型只使用自己创建并在退出时删除的临时文件，不读取用户的真实文件或凭据。

## 运行

```text
cd experiments/build-sandbox
npm install --ignore-scripts --no-audit --no-fund
npm run probe
```

实际输出：

```text
PASS: ordinary bundling included a synthetic file outside the plugin directory
PASS: the plugin source top-level statement was not executed during bundling
PASS: syntax-only TypeScript transform preserved an unresolved import
RESULT: esbuild bundling with ordinary user permissions is not a file isolation boundary
```

## 已验证

1. 以当前用户的普通权限执行 esbuild `bundle: true` 时，插件源码中的 `../outside.js` 可以让构建器读取插件目录外的合成文件，其字符串出现在构建结果中。实际产品中若允许模型控制 import 路径、构建器可读私密文件，构建产物可能带出私密内容。
2. 本实验的源码包含一个在运行时会创建标记文件的语句；编译完成后标记文件不存在。该观察只覆盖此实验的普通 esbuild 转换路径，不涵盖第三方 esbuild 插件、外部脚本、配置加载器或其他构建工具。
3. 不启用打包的 `transform` 对不存在的相对 import 仍返回结果，并保留 import。后续加载阶段仍须限制模块解析，这不是完整安全方案。

## 未验证及影响

本实验没有启用 AppContainer、Job Object 或其他操作系统隔离，也没有验证防网络访问、内存/CPU 配额、符号链接及竞争条件。路径字符串校验、源码审查或“编译时不执行 JS”无法取代构建期安全隔离。候选生产流程应在可验证的低权限、受限文件视图中构建，固定工具链、禁止未经授权的依赖和安装脚本；任何方案均需再做负向测试。

后续 [Windows 受限进程实验](../js-sandbox/RESULTS.md)使用相同版本 esbuild：授权工作目录内的文件成功打包，读取工作目录之外的合成文件遭拒。该实验单独限定了适用范围，仍需验证链接、竞态、依赖与网络。
