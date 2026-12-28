# Flow Studio

一个基于原生 Rust 的流程图画布渲染器，当前已经可以作为桌面应用和浏览器 WASM 应用运行。它把图数据、渲染场景和 GPUI 宿主拆开，在保持 React Flow 式节点/边交互语义的同时，为后续的缓存、裁剪、LOD 和自研 GPU 后端留出边界。

![Flow Studio 初始画面](docs/images/flow-studio-home.png)

另有独立的[手绘白板示例](examples/whiteboard/README.md)，使用 Excalidraw 的编辑工具与 `flow-render-wgpu` 的图集绘制层，可切换原版 Canvas 2D 做[性能对照](docs/whiteboard-performance.md)。

## 在 Web 项目中使用

React 和 Vue 的 `RustCanvas` 组件共用核心 SDK。参见 [React 接入](packages/react/README.md)、[Vue 接入](packages/vue/README.md) 和[双画布示例](examples/frameworks)。在仓库根目录运行 `npm run test:frameworks` 可生成三个本地安装包和可直接打开的 `artifacts/rust-canvas-engine-demo.html`。框架包用于内置流程节点，手绘白板仍是独立应用。

[`rust-canvas-engine` npm 包](packages/core/README.md)可独立挂载到网页中的一个容器。包里带有预编译 WASM 和 TypeScript 类型，宿主无需启动 Flow Studio。默认优先使用 WebGPU，初始化不可用时回退到 Canvas 2D。

在 Web 项目根目录运行 `npm install rust-canvas-engine`。在页面中放置 `<div id="flow" style="height:480px"></div>`，再调用以下代码。

```js
import { createFlow } from "rust-canvas-engine";

const flow = await createFlow(document.getElementById("flow"), {
  nodes: [
    { id: "a", title: "接收订单", kind: "trigger", position: { x: 0, y: 0 } },
    { id: "b", title: "审核订单", position: { x: 320, y: 0 } }
  ],
  edges: [{ source: "a", target: "b" }]
});
```

页面或组件卸载时调用 `flow.destroy()`。参见 [Vite 接入示例](examples/web-package/main.ts)和 [npm 打包与验证](docs/packaging.md#web-项目的-npm-包)。

## 当前已经具备

- **独立 wgpu 画布预览**。运行 Trunk 后打开 [示例流程](http://127.0.0.1:8080/?renderer=wgpu)、[图文节点](http://127.0.0.1:8080/?renderer=wgpu&scene=custom) 或[压力图](http://127.0.0.1:8080/?renderer=wgpu&scene=stress)。可打开编辑器导出的 JSON 并观察拖动、平移和缩放时的 GPU 写入量。默认编辑器继续使用 GPUI。适用范围和原生接入见 [wgpu 后端说明](docs/wgpu-renderer.md)。

- **流程文档与路由**。`flow-design-core` 提供节点、边、稳定的 `NodeId`/`EdgeId`、变更 revision、索引化查询和按端口方向计算的三次贝塞尔路由。
- **增量场景缓存**。文档保留最近的变更和每个节点的邻接边。局部移动只检查相关边，修改标题不重新计算路由。空间网格加速视口裁剪、框选和指针命中，大范围视图直接扫描连续数组。
- **React Flow 风格视口**：`Viewport { x, y, zoom }` 使用 `screen = flow * zoom + pan`，支持以指针为锚点缩放、fit-view 和滚轮平移。
- **画布交互**：拖动空白平移、节点拖动、Shift 多选与框选、边命中、Ctrl/Cmd + 滚轮缩放、Fit、添加步骤、删除、压力场景切换。
- **画布文件**。在「画布文件」中导入、导出 JSON，预览结构或下载 [JSON Schema](web/flow-document.schema.json) 与[分支示例](docs/examples/branch.flow.json)。浏览器自动保存草稿，手动存档单独保留。详见[画布格式与编辑操作](docs/canvas-document.md)。
- **编辑历史**。支持撤销、重做、复制、剪切和粘贴，拖动多个节点只产生一条记录。SDK 可批量提交操作，并订阅画布变更。
- **多端口连线**。选中节点后在「端口」中设置方向、所在边、位置、类型和上限。从实心输出端口拖到空心输入端口创建边，空白处松手取消。相同端点和端口组合会复用已有边。
- **GPU 绘制宿主**：GPUI 画布使用圆角 quad、贝塞尔路径、箭头、凸包裁剪和带缓存的 shaped text 绘制；Web 端由 GPUI 的 wgpu 后端驱动（WebGPU 优先，自动回退 WebGL2）。
- **Web SDK**：WASM 直接导出 `FlowSdk`，网页可以注册自定义节点类型、添加/更新/删除节点、添加边、选中元素并读取整图状态。`flow-sdk.js` 还提供异步 DOM 模板 API（`defineNodeTemplate` / `addTemplateNode` / `updateTemplateNode`），由浏览器测量模板并生成 `NodeRenderSpec` 交给 Rust 画布绘制。
- **性能监测与录制**。右侧展示交互 FPS、P95 帧间隔、内存趋势和 CPU 绘制分布。点击“开始录制”，操作后停止，可检查慢帧时间轴、导出 JSON 或导入历史文件对比。数据保留在本地，刷新或再次录制前请先导出。采样口径和文件字段见[性能监测](docs/performance.md)。
- **压力验证与优化**。内置压力图有 2560 个节点和 3768 条边，其中 2048 个为自定义 VNode 卡片。全景拖动复用静态连线分块和节点纹理，18% 起显示标题和进度，50% 起显示完整卡片。同机无头 Chrome 的 5 次 72 步拖动中，画布帧率中位数从 67.1 提高到 88.2 FPS，P95 帧间隔从 20.28 降至 12.09 ms。内嵌预览结果、测试条件和复现方式见[性能监测](docs/performance.md)。

## 运行

环境：Rust nightly（见 `rust-toolchain.toml`）、Windows 原生工具链；Web 需要 `trunk` 与 `wasm32-unknown-unknown` target。

```powershell
# 原生桌面
cargo run --bin rust-flow

# 浏览器开发服务器（Trunk 会监听并重建）
trunk serve
# 打开 http://127.0.0.1:8080
```

```powershell
# 单测
cargo test --workspace

# CPU 场景层基准（release）
cargo run --release -p flow-ui-render --example scene_bench

# WASM 检查 / 打包
cargo check --target wasm32-unknown-unknown --bin rust-flow
trunk build
```

## 连线演示

![拖动输出端口时的连线预览](docs/images/flow-studio-connect-preview.png)

1. 把鼠标移到节点右侧的输出端口上，端口会出现蓝色悬停光环。
2. 按住鼠标左键拖动，出现虚线贝塞尔预览；移动到可接收输入的节点上时，目标节点和输入端口会高亮，预览自动吸附到输入端口。
3. 松开左键创建边并自动选中，Inspector 会显示新边的 id 和端点。在空白处松开则取消，不修改文档。
4. 再次连接同一对节点不会产生重复边，而是选中已有边。

![连线创建成功后的画布](docs/images/flow-studio-connect-result.png)

端口规则：触发器和备注节点不能接收连线；输出节点和备注节点没有输出端口。可以在默认演示图中从 “表单已提交” 右侧端口拖到 “开始培育”。

## Web SDK 快速调用

页面已经加载 `/flow-sdk.js`，在控制台或自己的模块里可以直接调用：

```js
const sdk = await FlowSDK.create();

sdk.defineNodeType("llm", {
  baseKind: "ai",
  badge: "LLM",
  category: "AI GENERATION",
  accent: "#c026d3",
  tint: "#fae8ff",
  width: 260,
  height: 104,
});

const draft = sdk.addNode({
  id: "draft",
  type: "llm",
  title: "Draft reply",
  detail: "Claude · Support tone",
  x: 370,
  y: 40,
});

sdk.addEdge({ source: "n1", target: draft, label: "new" });
sdk.updateNode(draft, { title: "Draft reply v2" });
sdk.selectNode(draft);
sdk.fitView();
console.log(sdk.getGraph());
```

完整字段、返回值、错误约定和实现说明见 [Web SDK 文档](docs/web-sdk.md)。自定义节点推荐写法是 [React Flow 风格 VNode renderer](docs/custom-node-render-tree.md)：节点类型提供 `render({ data }) -> VNode`（`type` / `props.style` / `children`），Rust 使用 Taffy Flexbox 做布局、GPUI 做文本换行/重排/重绘；旧的 [HTML/CSS 模板测量](docs/custom-node-templates.md) 保留兼容。

### 自定义节点示例

启动 `trunk serve` 后打开 <http://127.0.0.1:8080/?example=custom-node>（或 `/custom-node-example.html`），会自动创建三个 React Flow 风格自定义节点「采集图片 → 视觉理解 → 输出结果」及两条连线。示例代码在 [`web/custom-node-example.js`](web/custom-node-example.js)：`EXAMPLE_NODE_TYPES` 给每个节点类型配置 `render: MediaCard`，`EXAMPLE_NODES` 只保存 `{ id, type, position, data }`。`MediaCard` 现在是更复杂的 328×304 卡片：阶段徽标 + 状态点、图片、强调色图标块 + 标题、说明、`data.tags` 生成的标签 chips、置信度进度条，全部由嵌套 VNode 子节点及各自的 `props.style` 构成。第一张图通过给定 Google goto 链接指向的 Lorem Picsum 照片（实际 CDN WebP URL，Picsum id 1055；原链接落到 picsum.photos HTML 首页，不能直接作 `<img src>`），另外两张图使用 `/analyze.png`、`/deliver.png` 静态资源。浏览器只执行 renderer、读取并登记图片字节；Flexbox 布局、文字换行、重排和重绘都在 Rust。真实 Chrome 验证脚本为 `node web/tests/custom-node-example-smoke.mjs`，会更新长标题与节点高度检查重排后的子节点位置。

## 工程结构

| crate | 职责 |
|---|---|
| [`flow-design`](crates/flow-design/src/lib.rs) | 供宿主使用的 Rust 引擎入口，按特性导出下列三个组件 |
| [`flow-web-canvas`](crates/flow-web-canvas/src/lib.rs) | `rust-canvas-engine` npm 包的 WASM 入口，使用独立画布，提供 WebGPU 与 Canvas 2D 绘制 |
| [`flow-design-core`](crates/flow-core/src/lib.rs) | 平台无关的文档、节点/边 ID、几何、路由、空间查询基础 |
| [`flow-ui-render`](crates/flow-ui-render/src/lib.rs) | 增量 `SceneCache`、`Viewport`、`Selection`、命中测试、主题、VNode 渲染树模型与校验；无 GPU/窗口依赖 |
| [共享渲染树布局](crates/flow-ui-render/src/node_layout.rs) | GPUI 和 wgpu 共用 Taffy Flexbox、文字测量与换行规则 |
| [`flow-render-wgpu`](crates/flow-render-wgpu/src/lib.rs) | 独立画布、图元实例、图文纹理图集及局部缓冲区更新 |
| [`flow-browser-gpui`](crates/flow-browser-gpui/src/lib.rs) | GPUI 画布后端、文本缓存、交互与 Inspector |
| [`flow-web-sdk`](crates/flow-web-sdk/src/lib.rs) | 面向浏览器的 WASM `FlowSdk` 导出、参数解析和 JS 桥接 |
| [`web/flow-sdk.js`](web/flow-sdk.js) | 等待 WASM 就绪、创建 SDK 实例并叠加模板 API 与 React Flow 风格 node renderer 的浏览器入口 |
| [`web/flow-render.js`](web/flow-render.js) | 执行 `render({ data }) -> VNode`，校验 React CSSProperties 子集、解析图片并发送 version 2 渲染树 |
| [`web/flow-dom.js`](web/flow-dom.js) | 保留兼容的 HTML/CSS 模板测量路径，并提供图片解码/登记辅助；还导出 `FLOW_TEMPLATE_BASE_CSS`、`resolveImageAsset` |
| [`web/custom-node-example.js`](web/custom-node-example.js) | 自定义图片节点示例，通过 Web SDK 在 `?example=custom-node` 下自动运行 |
| [`web/custom-node-example.html`](web/custom-node-example.html) | 示例快捷入口，跳转到 `?example=custom-node` |
| [`rust-flow`](src/main.rs) | 原生/浏览器启动入口、字体加载、窗口创建 |

架构取舍、参考来源、性能数据和下一阶段见 [渲染架构说明](docs/rendering-architecture.md)，Web 调用见 [Web SDK 文档](docs/web-sdk.md)。

## 验证范围

- `cargo test --workspace`：全部通过（文档/路由/场景缓存/视口/选择/主题/示例文档/节点类型/端口与连接目标/模板描述校验）。
- `cargo check --target wasm32-unknown-unknown --bin rust-flow` 与 `trunk build`：通过。
- 无头浏览器（WebGL2 / SwiftShader）：验证初始绘制、节点选择、节点拖动、边选择、Fit、压力场景、缩放与视口裁剪，并保存截图。
- 连线：无头浏览器已实际从 `表单已提交` 的输出端口拖到 `开始培育` 的输入端口，验证连线预览、新增边 `e7`、自动选中、重复连接不重复建边、空白处松开取消；详见 [连线截图](docs/images/flow-studio-connect-preview.png) 与 [结果截图](docs/images/flow-studio-connect-result.png)。
- Web SDK：无头浏览器已实际执行 `FlowSDK.create()`、`defineNodeType`、`addNode`、`addEdge`、`updateNode`、`removeNode`、`getGraph`，自定义节点与边在画布上正确出现。
- 旧 HTML/CSS 模板节点（兼容）：`node web/tests/template-smoke.mjs` 在真实无头 Chrome 中验证 `div > img + title + detail` 的模板描述、props 更新重新测量、长文本拆行、图片 `src` 地址矩阵（相对、绝对、协议相对、blob、data、CORS 与 SVG 回退）、不支持的样式阻止创建，并保存 1× DOM 预览与画布截图进行对照（`target/screenshots/`）。
- VNode 渲染器：`node web/tests/custom-node-example-smoke.mjs` 打开 `/?example=custom-node`，验证三个 React Flow 风格 `render(data)` 节点、两条连线和默认选中；随后更新 data 中的长标题和节点高度，验证 Rust 重新布局、文字换行后子节点位置正确。初始截图 `target/screenshots/custom-node-example.png`，重排截图 `target/screenshots/custom-node-example-reflow.png`。
- 压力拖动性能：`node web/tests/stress-performance.mjs` 在无头 Chrome 中点击“压力测试”，用 CDP 拖动 `n1` 72 步并同时采样 rAF 与 `getPerformance()`。设置 `FLOW_PERF_PROBE=1` 可单独检测帧回调和缓冲区写入。优化前后见 [性能监测](docs/performance.md)。
- 未在本环境完成：原生窗口的人工操作回归、真实硬件 GPU 的帧时间/FPS 基准、百万节点级的数据。
