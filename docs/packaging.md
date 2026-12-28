# Rust 与 Web 项目的接入与发布

## Web 项目的 npm 包

原生 JS/TS 项目运行 `npm install rust-canvas-engine`。已有框架的项目按需运行 `npm install rust-canvas-engine-react` 或 `npm install rust-canvas-engine-vue`，npm 会自动安装核心依赖。用法见 [Web 接入说明](../packages/core/README.md)、[React 组件](../packages/react/README.md)和 [Vue 组件](../packages/vue/README.md)。核心包通过 `flow-web-canvas` 将 `flow-design` 编译到 WASM，JS 入口按需初始化。使用方不需要额外的构建插件或服务。

### 从源码打包

仓库根目录的 npm 工作区包含 `packages/core`、`packages/react` 和 `packages/vue`。同一组目录也列在 `pnpm-workspace.yaml`。下面的构建和验证命令使用 npm。

| 安装包 | 当前能力 |
| --- | --- |
| `rust-canvas-engine` 0.1.1 | 原生 JS/TS、两种 `createFlow` 签名、内置节点、增删节点和边、视口、拖动、选择和实例销毁 |
| `rust-canvas-engine-react` 0.1.0 | React 18/19 的 `RustCanvas`、受控数组、`onNodesChange`、`onEdgesChange`、`onReady` 和 ref |
| `rust-canvas-engine-vue` 0.1.0 | Vue 3.3+ 的 `RustCanvas`、`v-model:nodes`、`v-model:edges`、`@ready` 和组件引用 |

在仓库根目录运行 `npm run pack:web` 可生成三个本地归档。两个框架归档通过 `bundleDependencies` 带上同一版预编译核心，已有对应框架的项目只需安装所选的一个归档。将文件复制到宿主项目后，按项目类型执行 `npm install ./rust-canvas-engine-react-0.1.0.tgz` 或 `npm install ./rust-canvas-engine-vue-0.1.0.tgz`。用法见 [React 示例](../examples/frameworks/ReactCanvas.tsx) 和 [Vue 示例](../examples/frameworks/VueCanvas.vue)。

`npm run test:frameworks` 会重新打包，创建独立临时项目，从归档安装，运行 Vue 和 TSX 类型检查、Vite 构建和 Chrome 交互验证。成功后可离线打开 `artifacts/rust-canvas-engine-demo.html`。同时使用两个本地归档时，示例安装顶层核心并通过 Vite 的 `resolve.dedupe` 共享一份 WASM。公开发布使用 `npm pack --workspaces`，两个框架包通过普通依赖共享核心。

### 通过 GitHub Actions 发布到 npm

[发布工作流](../.github/workflows/publish-npm.yml)只接受手动触发，只从 `xh20220630/rust-flow` 的 `master` 构建。需要一次性完成以下配置。

1. 先将工作流、脚本、三个工作区、框架示例和对应的 Rust 源码及锁文件合入 GitHub 的 `master`。
2. 在每个包的 npm Settings → Trusted publishing 添加 GitHub Actions。Owner 填 `xh20220630`，Repository 填 `rust-flow`，Workflow filename 填 `publish-npm.yml`，Environment 留空。勾选允许直接执行 `npm publish`。无需设置长期 npm 令牌或更改账号的双重验证。
3. 在对应包有新版本待发时设置绑定。按 [npm 可信发布文档](https://docs.npmjs.com/trusted-publishers/)，每个新绑定需要在两天内首次成功发布，跳过已有版本不会激活绑定。

后续维护时升级需要发布的包版本，同步核心 crate 版本、框架依赖范围和 `examples/frameworks/package.json` 中的归档文件名。将改动合入 `master` 后，在已有 GitHub CLI 登录的终端运行 `npm run release:web`。该命令触发远端工作流，本机未提交的内容不会上传。用 `gh run list --workflow publish-npm.yml` 查看结果。

构建任务运行单元测试、构建 WASM、打包并在示例里验证三个归档。只有独立的发布任务可以申请 OIDC 临时凭证。它依次处理核心、React、Vue，跳过相同版本，阻止回退，并下载刚发布的归档核对 SHA-512。手动在本地运行 `npm publish` 仍使用 npm 的常规身份验证。

本地核对公开发行计划时，将三个正式归档放入同一个空目录，例如先运行 `mkdir release-check`，再执行 `npm pack --workspaces --pack-destination release-check` 和 `node scripts/publish-web.mjs release-check`。检查命令只读取 npm 的公开版本，不会上传。

### 流程图和手绘白板的边界

流程图的独立入口为 `crates/flow-web-canvas`。构建脚本用 Cargo 和 wasm-bindgen 直接产生浏览器模块，预编译 WASM 内嵌在相对路径加载的 `engine.js` 中。宿主无需 Trunk。JS 负责 DOM 和事件，Rust 负责图校验、场景、命中和绘制。各画布独立持有实例，框架卸载会取消进行中的初始化并释放画布。SDK 不写入 IndexedDB。

`examples/whiteboard` 仍使用 Trunk、固定的 `/engine/` 地址、页面级 `window.flowEngine` 和 `window.__flow`，并由示例应用保存 IndexedDB 草稿。`build.mjs` 在构建期间修改 Excalidraw 0.18.1 的静态绘制循环。要独立分发白板，还需把渲染钩子按画布隔离、拆出挂载与销毁 API、改造资源地址和草稿策略，并随适配产物保留授权。当前三个包均不提供 Excalidraw 白板编辑器。

### 单独构建核心包

维护者需要 Node.js 与 npm、仓库指定的 Rust 工具链、`wasm32-unknown-unknown` 目标和与 `Cargo.lock` 一致的 `wasm-bindgen-cli`。打包脚本优先读取 `WASM_BINDGEN` 指定的可执行文件，再尝试 Windows 上 Trunk 的版本缓存和 PATH。

在仓库根目录运行以下 PowerShell 命令。

```powershell
New-Item -ItemType Directory -Force artifacts | Out-Null
Push-Location packages/core
npm test
npm pack --pack-destination ../../artifacts
Pop-Location
```

`prepack` 会构建 release WASM 并生成可延迟加载的 `engine.js`。内嵌二进制可避免宿主配置静态资源目录，代价是 Vite 会提示单个异步模块超过默认大小。发布包只包含 JS 入口、引擎、类型、清单、许可证与使用说明。

### 验证和发布

示例项目默认从公共 npm 安装已发布版本。要验证未发布的候选包，在下面的 `npm install` 之后执行 `npm install --no-save ../../artifacts/rust-canvas-engine-0.1.1.tgz`，将文件名替换为本次构建的版本。更新版本时同步检查 `crates/flow-web-canvas/Cargo.toml`、`packages/core/package.json`、示例依赖和锁文件。

```powershell
Push-Location examples/web-package
npm install
npm run build
npm test
npm run dev
```

测试需要本机 Chrome。它会验证拖动、缩放、切换渲染器、错误回滚、多个实例、容器尺寸变化、销毁和无 WebGPU 环境的自动回退。

在仓库根目录执行 `npm publish ./artifacts/rust-canvas-engine-0.1.1.tgz --dry-run --access public` 预演。确认包名、版本、内容和 npm 登录身份后，对同一份已验证的压缩包执行正式发布。预演不会上传或预留包名。发布成功前，请将 `.tgz` 交给接入方安装。参见 [npm pack](https://docs.npmjs.com/cli/v11/commands/npm-pack/) 和 [npm publish](https://docs.npmjs.com/cli/v11/commands/npm-publish/)。
