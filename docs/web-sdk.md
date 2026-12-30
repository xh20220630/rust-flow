# Flow Studio Web SDK

Flow Studio 会把 `FlowSdk` 类直接导出到 WASM 绑定中。网页可以定义自己的节点类型、创建节点和边、更新或删除节点，并直接驱动当前页面里的 GPU 画布。SDK 不维护第二份图数据：`getGraph()` 读取的就是渲染器正在使用的文档。

![通过 JavaScript SDK 定义并渲染的节点图](images/flow-studio-sdk.png)

## 快速开始

开发服务器启动后，页面已经加载了 [`web/flow-sdk.js`](../web/flow-sdk.js)。在浏览器控制台或你的模块里执行：

```js
const sdk = await FlowSDK.create();

// 1. Web 端定义一个 AI 节点类型
sdk.defineNodeType("llm", {
  baseKind: "ai",
  badge: "LLM",
  category: "AI GENERATION",
  accent: "#c026d3",
  tint: "#fae8ff",
  width: 260,
  height: 104,
  defaultTitle: "New prompt",
  defaultDetail: "Model and temperature",
});

// 2. 用这个类型添加节点。x、y 是流程空间坐标
const input = sdk.addNode({
  id: "incoming",
  type: "trigger",
  title: "Payment received",
  detail: "Stripe webhook",
  x: 40,
  y: 140,
});
const draft = sdk.addNode({
  id: "draft",
  type: "llm",
  title: "Draft reply",
  detail: "Claude · Support tone",
  x: 370,
  y: 100,
});

// 3. 用节点 id 连接
const edge = sdk.addEdge({ source: input, target: draft, label: "new" });

sdk.updateNode(draft, { title: "Draft reply v2", x: 390 });
sdk.selectNode(draft);
sdk.fitView();
console.log(sdk.getGraph());
```

`FlowSDK.create()` 是异步的：它会等待 WASM 初始化并收到 `flow-studio-ready` 事件，随后返回真正持有 WASM 方法的 `FlowSdk` 实例。节点、边和选择等普通方法同步更新文档并唤醒 GPUI 重绘；三个自定义模板方法（`defineNodeTemplate`、`addTemplateNode`、`updateTemplateNode`）需要浏览器测量，因此返回 Promise。

使用 `defineNodeType({ render })` 的 React Flow 风格节点，由浏览器执行 renderer 并解析图片，`sdk.addNode()` / `sdk.updateNode()` 对这种类型返回 Promise；不使用 `render` 的内置节点和旧模板 API 仍按原有同步/异步约定调用。

如果不想使用全局 `FlowSDK`，可以直接等待 Trunk 提供的全局绑定：

```js
await new Promise((resolve) => {
  if (globalThis.__FLOW_STUDIO_READY__) resolve();
  else addEventListener("flow-studio-ready", resolve, { once: true });
});
const sdk = new window.wasmBindings.FlowSdk();
```

## 节点类型

`sdk.defineNodeType(key, definition)` 注册后，节点就能通过 `addNode({ type: key })` 使用。重复注册同名类型会覆盖定义；已经创建的节点保留创建时解析出的样式，不会跟着改色或改文字。

| 字段 | 类型 | 说明 |
|---|---|---|
| `baseKind` | string | 基础语义类别：`trigger`、`action`、`ai`、`logic`、`output`、`note`，默认 `action` |
| `template` | string | 自定义外观模板的键名。设置后节点应由 `addTemplateNode()` 创建，实际外观由模板绘制；`badge`/`category`/`accent`/`tint` 不再参与绘制 |
| `render` | function | React Flow 风格自定义 renderer：`({ data, id, type, width, height }) => VNode`；由 SDK 的 JS 包装层提取并页面级保存。使用后节点以 `await sdk.addNode(...)` 创建，详见 [VNode 渲染树](custom-node-render-tree.md) |
| `badge` | string | 徽标中的 1–4 个字符，例如 `LLM`、`OK?` |
| `category` | string | 页脚类别名称，1–40 个字符 |
| `accent` | string \| number | 强调色，`#RRGGBB` 或 `0x000000..0xFFFFFF` 整数 |
| `tint` | string \| number | 徽标底色，格式同 `accent` |
| `width` / `height` | number | 默认节点尺寸，范围 40–2000 |
| `defaultTitle` | string | 添加节点时未提供 `title` 的默认标题 |
| `defaultDetail` | string | 添加节点时未提供 `detail` 的默认详情 |

未提供的字段使用 `baseKind` 对应的内置默认值。SDK 默认已经注册了六个内置类型：`trigger`、`action`、`ai`、`logic`、`output`、`note`。

## 添加节点

```js
const id = sdk.addNode({
  id: "optional-custom-id", // 可选；未提供时自动生成 node-1、node-2…
  type: "llm",              // 可选；默认 action
  title: "Draft reply",     // 可选；默认取节点类型的 defaultTitle
  detail: "Claude · tone",  // 可选；默认取节点类型的 defaultDetail
  x: 370, y: 40,            // 流程空间位置；两个都省略时自动放在视口中心附近
  width: 260, height: 104,  // 可选；默认取节点类型尺寸
});
```

返回值是字符串 id。`x` 和 `y` 只能同时提供或同时省略。每个节点 id 在图中必须唯一；节点消失后，该 id 可以再次使用。

现有演示图的节点可以通过内部别名引用：`n1` 是 “表单已提交”，`n4` 是 “是否符合条件？”，依此类推；`getGraph()` 会给出当前所有节点的实际 id。SDK 添加的节点返回并使用你提供的自定义 id（或自动生成的 `node-N`）。

## 自定义节点：React Flow 风格 `render(data)`（推荐）

节点类型提供一个 renderer，返回 DOM 树形状的 VNode；每个子节点有自己的 `props.style`（React CSSProperties 的 camelCase 名称），而布局、文本换行、重排、重绘都在 Rust/Taffy/GPUI 中完成。节点实例使用 `{ id, type, x, y, data }`，对应 React Flow 的 `nodes`：

```js
sdk.defineNodeType("image-capture", {
  baseKind: "trigger",
  width: 304,
  height: 212,
  render: ({ data }) => ({
    type: "div",
    props: { style: { display: "flex", flexDirection: "column", padding: 12, gap: 8, backgroundColor: "#fff" } },
    children: [
      { type: "img", props: { src: data.image, style: { width: "100%", height: 104, objectFit: "cover" } } },
      { type: "span", props: { style: { fontSize: 16, color: "#14213d" } }, children: [data.title] },
    ],
  }),
});

const id = await sdk.addNode({
  id: "capture", type: "image-capture", x: 40, y: 220,
  data: { image: "/capture.png", title: "采集图片" },
});

await sdk.updateNode(id, { height: 244, data: { title: "一个会自动换行的新标题" } });
```

`render` 只接收 `{ data, id, type, width, height }`，不接收 DOM/window，也不产生测量结果。浏览器只执行 renderer、读取并登记图片字节；VNode 树 -> `NodeRenderSpec(version: 2, tree)` -> Rust 校验 -> Taffy Flexbox 布局 -> GPUI 绘制。`data` 目前是字符串表，`updateNode` 对 data 浅合并，新的 renderer 结果会让 Rust 重新布局与重绘。

完整契约、支持的样式和边界（`display: flex/block/none`、row/column、padding/gap、flex、颜色、圆角、字号/行高、`objectFit` 等）见 [React Flow 风格自定义节点渲染](custom-node-render-tree.md)。可运行示例：`/?example=custom-node`（或 `custom-node-example.html`）。

## 旧方案：HTML/CSS 模板测量（保留兼容）

此路径仍然可用，但当前示例和推荐写法已改为上面的 VNode renderer。调用方用原生 `<template>`、CSS 和 `data-flow-bind` 声明节点外观，转换层在浏览器中完成测量，生成 `NodeRenderSpec(version: 1, ops)` 后交给现有 Rust/GPUI 画布绘制，详见 [自定义节点模板渲染](custom-node-templates.md)。

```js
const template = document.querySelector("#llm-card");

await sdk.defineNodeTemplate("llm-card", {
  source: template, // 也支持 HTML 字符串、Element、DocumentFragment
  props: {
    title: { type: "string", default: "New prompt" },
    detail: { type: "string", default: "Model and temperature" },
  },
});

sdk.defineNodeType("llm", {
  baseKind: "ai",
  width: 280,
  height: 104,
  template: "llm-card",
});

const id = await sdk.addTemplateNode({
  id: "draft",
  type: "llm",
  props: { title: "Draft reply", detail: "Claude · Support tone" },
  x: 370,
  y: 100,
});

await sdk.updateTemplateNode(id, { props: { title: "Draft reply v2" } });
```

模板内容示例见 [设计文档的 DOM 示例](custom-node-templates.md#33-模板里的-dom-示例)；真实浏览器用例为 `template-smoke.mjs`。当前运行示例已改用上面的 VNode renderer。要点：

- `data-flow-bind="title"` 把该元素的纯文本内容绑定到 `props.title`；`props` 仅支持字符串。
- `<img>` 在模板里直接写 `src` 即可。浏览器转换层按 `currentSrc` 读取相对地址、协议相对地址、绝对 HTTP(S) URL、blob 或 data URL，跨域需要 CORS；GPUI 不直接解码的格式由浏览器栅格化为 PNG；随后用内容哈希调用 `sdk.registerImageAsset(key, mime, bytes)` 登记，`renderSpec` 里的 `assetId` 只引用该资源，不携带 URL 或像素。
- 模板节点尺寸来自 `defineNodeType`（或 `addTemplateNode` 的 `width`/`height` 覆盖），不靠 DOM 撑开节点。
- `addTemplateNode` / `updateTemplateNode` 是异步的；新 props 会重新测量并连同新 `renderSpec` 一起提交。`sdk.addNode()` 不能直接创建模板节点，调用会报错。
- `updateTemplateNode(id, patch)` 接受 `props`、`title`、`detail`、`width`、`height`、`x`、`y`；节点不存在时返回 `false`。当模板声明了同名 `title`/`detail` props 时，这两个 legacy 字段会随 props 同步。
- 移动位置等不改变外观的操作仍可用同步 `sdk.updateNode(id, { x, y })`。对模板节点直接通过 `updateNode` 改 `title`/`detail`/尺寸会被拒绝，需要走 `updateTemplateNode`。
- V1 只允许 `div`、`span`、`p`、`img`、`br` 和文本节点；字体为 IBM Plex Sans 主字体 + Noto Sans SC 中文回退，仅 400 字重；`<img>` 的 `src` 支持相对地址、协议相对地址、绝对 HTTP(S) URL、blob 和 data URL（跨域需 CORS）；转换层读取后登记为内容寻址图片资源，SVG 等格式由浏览器栅格化为 PNG。完整支持/禁止列表见 [自定义节点模板渲染](custom-node-templates.md#4-v1-支持的-domcss-子集)。
- `defineNodeTemplate` 定义标签/属性规则，完整计算样式在第一次测量节点时校验：不支持的 CSS 会抛出带元素描述的错误，节点不会加入图中。

## 整图与编辑历史

完整文件使用 `sdk.exportDocument()` 或 `sdk.exportDocumentJson()` 生成，`sdk.importDocument(objectOrText)` 校验后替换画布。文件包含自定义绘制树、被引用图片、视口与选区。`getGraph()` 适合查询，不含完整资源。

- `sdk.undo()`、`sdk.redo()` 和 `sdk.getHistory()` 管理会话内最近 100 步编辑。
- `sdk.copySelection()`、`sdk.cutSelection()` 和 `sdk.paste()` 使用当前画布的内部剪贴板。
- `sdk.applyBatch(commands)` 把同步写入合并为一步，失败时回滚。
- `await sdk.save()`、`await sdk.restore()` 操作当前工作区的手动存档。
- `sdk.on("document:change", handler)` 返回退订函数，也支持 `once` 与 `off`。

字段、示例、事件与存储边界见[画布文件与编辑操作](canvas-document.md)。

## 边

```js
const edgeId = sdk.addEdge({
  source: "hook",
  target: "draft",
  label: "auto", // 可选
});
```

`source`/`target` 可以是自定义节点 id，也可以是 `n1` 这样的内部别名。返回值是 `e<数字>` 形式的边 id，后续传给 `selectEdge()` 或 `removeEdge()`。不能创建自环，端点必须存在。`clear()` 或删除节点后，文档内部的下一个边编号不保证连续，始终以返回值为准。

节点类型与实例均支持 `ports`，通过 `updateNode(id, { ports })` 整组更新。端点有多个同向端口时，需要显式指定 `sourcePort` 或 `targetPort`。拖拽、SDK 和文件导入共用方向、数据类型与连接上限校验。重复调用 `addEdge` 连接同一对端口返回已有边 ID。

## 查询与修改

| 方法 | 返回值 | 作用 |
|---|---|---|
| `sdk.getGraph()` | object | 返回 `{ nodes, edges, nodeTypes, selection, viewport }` |
| `sdk.getNode(id)` | object 或 null | 按脚本别名或内部 ID 查询，字段同 `getGraph().nodes` 中的单个节点 |
| `sdk.getNodeType(key)` | object 或 null | 按类型名查询，字段同 `getGraph().nodeTypes` 中的单个定义 |
| `sdk.updateNode(id, patch)` | boolean 或 Promise<boolean> | 普通节点同步更新，VNode 节点异步更新，单独修改坐标时复用渲染树。节点不存在返回 `false` |
| `sdk.removeNode(id)` | boolean | 删除节点及全部相连边；节点不存在返回 `false` |
| `sdk.removeEdge(edgeId)` | boolean | 删除一条边；边不存在返回 `false` |
| `sdk.clear()` | void | 清空节点和边，保留节点类型定义、相机位置和已登记的图片资源 |
| `sdk.selectNode(id)` | boolean | 选中节点并同步 Inspector |
| `sdk.selectEdge(edgeId)` | boolean | 选中边 |
| `sdk.clearSelection()` | void | 清除选择 |
| `sdk.fitView()` | void | 将整张图适配进当前画布 |
| `sdk.isReady()` | boolean | 当前页面是否已完成桥接登记 |
| `sdk.getPerformance()` | object | Rust 性能快照，包含交互帧间隔序列、WASM 容量、绘制拆分、同步耗时、缓存复用、拖动末帧统计和绘制对象数。浏览器面板单独采样页面内存、JS 堆和长任务。详见[性能监测](performance.md) |
| `sdk.startPerformanceRecording()` | number | 启动当前画布的逐帧录制，返回与 performance.now() 同源的起始时刻。每个画布同时只能有一个录制方，面板录制期间请勿重复启动或取走数据 |
| `sdk.drainPerformanceRecording(stop)` | object | 取走当前批次的 frames、events、droppedFrames 和 droppedEvents。传 true 同时停止。建议每秒读取，每批最多缓存 4096 帧和 4096 个事件。浏览器面板在此基础上补充内存、长任务及汇总 |
| `sdk.registerImageAsset(key, mime, bytes)` | void | 低层接口：登记模板绘制描述可引用的内容寻址图片资源；普通调用方直接依赖 `flow-dom.js` 的 `<img>` 处理即可 |

`getGraph()` 中每个节点的字段：

```json
{
  "id": "draft",
  "nodeId": "n2",
  "type": "llm",
  "kind": "ai",
  "title": "Draft reply v2",
  "detail": "Claude · concise tone",
  "x": 380,
  "y": 28,
  "width": 260,
  "height": 104,
  "badge": "LLM",
  "category": "AI GENERATION",
  "accent": "#c026d3",
  "tint": "#fae8ff",
  "template": "llm-card",
  "props": { "title": "Draft reply v2", "detail": "Claude · Support tone" }
}
```

其中 `id` 是脚本侧别名，`nodeId` 是核心文档中的稳定数字标识（`n2`）。普通节点的 `template` 为 `null`、`props` 为空对象；节点类型定义中的 `nodeTypes[].template` 给出关联模板键名。`getGraph()` 每次都会从同一份文档和场景实时生成结果。

非法操作会抛出 JavaScript `Error`，例如未知节点类型、重复 id、未知边端点、颜色格式错误、坐标只传一个或节点标题为空。

## 工作方式

```text
JS 代码
  → FlowSdk（flow-web-sdk，WASM 导出）
  → web_bridge::dispatch（线程本地保存 AsyncApp + Entity<FlowStudio>）
  → FlowStudio 的 sdk_* 方法
  → Document（revision 递增） → SceneCache::sync → cx.notify + AsyncApp::refresh
  → GPUI GPU 画布下一帧显示
```

- `FlowStudio::new()` 在自己的 `new` 回调末尾登记桥接器，并向网页派发 `flow-studio-ready` 事件和设置 `__FLOW_STUDIO_READY__`。
- WASM 导出对象没有第二份业务数据；它只解析参数并调用 `FlowStudio` 的 SDK 方法。
- 写入后按变更记录同步场景，随后通过 `AsyncApp::refresh()` 唤醒渲染循环。
- 查询通过 `web_bridge::read` 读取实体，不请求额外绘制。VNode 和 DOM 模板按需查询节点与类型。单节点操作无需序列化全图，整图存档使用 `exportDocumentJson()`。
- `web/flow-sdk.js` 负责等待初始化、构造 WASM 类并挂载 `globalThis.FlowSDK`；它把 [`flow-dom.js`](../web/flow-dom.js) 的模板方法装饰到 SDK 实例上。模板定义在浏览器侧，`NodeRenderSpec` 是与文档分开的派生缓存，不包含图算法或第二份文档。

## 当前边界

- 这是浏览器全局 SDK 与 WASM 导出，尚未发布 npm 包或生成 TypeScript 声明文件；字段约定见本文。
- 自定义节点有两套渲染路径：推荐的 [VNode renderer](custom-node-render-tree.md)（Flexbox 子集、Rust 布局/换行/重排）和保留的 [HTML/CSS 模板测量](custom-node-templates.md)（浏览器测量绝对坐标，version 1）。两者都不是任意 HTML/CSS/SVG，不支持交互、动画、Inspector 直接编辑 data/props 或 DOM 浮层；外链图片需要 CORS，当前没有占位图/失败重试。
- 节点类型名区分大小写；类型覆盖只影响之后新建的节点。
- 自动草稿保存在当前站点和工作区的 IndexedDB 中。重新加载后，已导入的自定义节点可显示原有内容。若要执行动态渲染，需要宿主重新注册模板或 renderer。

## 验证

无头 Chrome（WebGL2 / SwiftShader）实际执行了以下流程并截图验证：

1. `await FlowSDK.create()` 等待初始化并取得导出实例；
2. `clear()` 后注册自定义 `llm` 与 `review` 节点类型；
3. 添加 5 个节点、4 条边，以及一个自动生成 id 的临时节点并删除；
4. 更新 `draft` 的标题、详情和位置，选中它并 `fitView()`；
5. 验证 `getGraph()` 返回 5 个节点、4 条边、8 个类型定义，节点的 `badge`、`accent`、`type` 与更新后的文字均正确；
6. 验证未知类型、重复 id、未知端点、只传 x、非法颜色都会抛出错误；
7. 截图确认画布上真实出现了自定义颜色、徽标、宽度和位置的节点与边。
8. 自定义模板节点：`node web/tests/template-smoke.mjs` 在真实无头 Chrome 中执行 `trunk build` 产物，验证 `div > img + title + detail` 的绘制描述、props 更新后的重新测量、长文本拆行、非法标签/样式拒绝，并在 1× 缩放下保存 DOM 预览与画布截图的对照（截图位于 `target/screenshots/`）。详见 [自定义节点模板渲染](custom-node-templates.md)。
9. 自定义节点示例（VNode）：`node web/tests/custom-node-example-smoke.mjs` 打开 `/?example=custom-node`，验证三个 React Flow 风格 renderer 节点、两条连线和默认选中；卡片含阶段徽标、状态点、icon chip、标题、说明、`data.tags` 生成的标签 chips 与置信度进度条，第一张图片通过 Lorem Picsum 远程 URL 加载，另两张通过本地 URL 加载。随后更新 data 中的长标题与节点高度，验证 Rust 重新布局、换行后子节点不再重叠，并保存 `target/screenshots/custom-node-example-reflow.png`。

## 自定义拓扑画布

`rust-canvas-engine@0.2.0-dlab.28` 提供 `createScene({ ownerDocument, signal, renderer })`，供使用自定义设备、路径、选区和手势的编辑器调用。宿主负责把 `scene.canvas` 插入对应文档。每张画布有独立的图集和实例，WASM 编译结果共享。

1. 默认使用 `auto`。非安全上下文或无 WebGPU 时直接选择 WebGL2。WebGPU 初始化失败时用新画布创建 WebGL2 上下文。两种 GPU 后端都不可用时向宿主报告初始化失败。自定义场景没有屏幕 Canvas 2D 后端。可用 `scene.renderer` 或画布的 `data-renderer` 查看实际后端。初始化完成后后端固定。取消、WASM 加载失败或指定后端不可用会拒绝 Promise。
2. 用 `texture(key, width, height, paint, density)` 在离屏图集写入图片或字形。尺寸使用 CSS 像素，默认采样倍率为 2。相同键只绘制一次，内容和字体变化时要更换键。传入可安全绘制和导出的同源或已授权跨域图片。
3. 调用 `sprite` 放置图块，调用 `path` 绘制线段或三次曲线，宽度和虚线间距按世界坐标设置。图元按层号和首次插入顺序绘制。同一个键会更新原实例，`remove` 只删除实例。
4. 在帧回调中提交 `draw({width, height, x, y, zoom, dpr})`。画布左上角为屏幕原点，世界坐标乘以 zoom 再加上 x、y。暂时不可用时返回 null，宿主可下一帧重试。返回值中的 instances 是本次提交的实例数，局部更新时只统计重绘区域。
5. 两个后端共用 Rust 维护的拓扑索引、相机、wgpu 图集和着色器，只上传新增图集行。画布不超过一千万物理像素时保留缓存纹理，相机不变且变更范围不超过半屏时只重画受影响区域。WebGPU 直接将缓存复制到表面。WebGL2 通过整数纹理批量读取实例，将缓存绘制到表面。两者均无需将画面读回主线程。
6. 图集最多六页，每页 2048 × 2048。移除实例不会立刻回收共享图块。内容批量变化时使用 `clear()`，之后重新提交图块和实例。容量不足会抛出 RangeError。离开页面调用 `destroy()` 或取消挂载信号。两者均可重复执行。

```js
import { createScene } from "rust-canvas-engine";

/** 在宿主容器内渲染标签和连线，卸载时宿主取消 signal。 */
async function mountLabel(host, signal) {
  const scene = await createScene({ ownerDocument: host.ownerDocument, signal });
  signal.throwIfAborted();
  host.append(scene.canvas);
  signal.addEventListener("abort", () => scene.canvas.remove(), { once: true });
  const label = scene.texture("设备 A", 90, 24, ctx => {
    ctx.fillStyle = "#123456";
    ctx.font = "14px sans-serif";
    ctx.fillText("设备 A", 4, 17);
  });
  scene.sprite("device", 2, label, { x: 10, y: 24 });
  scene.path("link", 1, [{ start: { x: 100, y: 36 }, end: { x: 226, y: 96 } }],
    { color: [0.1, 0.2, 0.4, 1], width: 2 });
  // 画布 CSS 尺寸由宿主设置，像素尺寸交给 SDK。
  scene.canvas.style.cssText = "width:320px;height:180px";
  scene.draw({ width: 320, height: 180, x: 0, y: 0, zoom: 1, dpr: devicePixelRatio });
  return scene;
}
```

需要固定后端时传入 `renderer` 为 `"webgl2"` 或 `"webgpu"`。原有的 `createGpuScene(canvas, { signal })` 只接受未绑定其他上下文的画布，仍要求 WebGPU。内置卡片继续使用 `createFlow` 或 `createCanvas2DRenderer(context, { signal })`，后者需要手动调用 `free()`。

### 自定义拓扑交互

同一画布调用 `setGraph(nodes, edges)` 一次，或在数据分批到达时调用 `updateNodes`、`updateEdges`、`removeGraph`，最后 `flushGraph()`。节点和边各用独立的稳定整数槽位，范围为 1 到 16777215。坐标统一使用世界像素。每个节点占 5 列（槽位、左、上、右、下），每条边占 7 列（槽位、起点、终点和手动折点的左上右下界）。没有折点可写 1、1、0、0。删除节点时连带移除它的边。

- `queryRect(rect, ratio, edges)` 返回窗口相交项，设备框选可传覆盖比例。首次挂载和越过预取区时创建可见实例，未移动的相机无需反复重传所有图元。
- `flushGraph()` 返回需刷新走线的槽位，`ports(id)` 给出两组端点位置和出线方向。先画 `path`，再调用 `setRoute(id, key, labels)` 复用同一组细分线段进行命中。离开窗口后可省略 key 释放精确命中缓存。
- `setParts` 接受设备内的子区域。命中顺序为设备及其局部矩形、端口标签、线段。`hitTest` 的半径为世界像素，固定屏幕热区需除以相机倍率。`setSelection` 返回变化的设备槽位。
- `internalEdges(ids)` 按设备邻接表查询两端同属一组的连线，适用于框选边界和区域平移时的手动折点。设备和连线需先提交到交互模型，查询不改变当前选择。
- 连续移动设备时用 `previewNodes(rows)` 写入世界坐标，每帧调用 `flushGraph()` 获取需要随动的边。松手后先写入最终位置，再调用 `finishMoves()` 和 `flushGraph()`，此时才重新排序端口、查询起点和落点影响的连线。取消手势时先用 `previewNodes` 写回原位，再走相同的结束流程。
- `beginDrag` 和 `dragTo` 返回未施加业务限制的候选位置，宿主叠加吸附、访问权限和区域约束后通过 `previewNodes` 交回。结束时传入第三个参数 true。相机使用 `panBy` 和 `zoomAt`。
- `drawText` 在图集中缓存文字，`rectangles` 批量绘制纯色缩略图。`exportImage` 提交指定相机并同步复制当前画布。导出屏外区域时宿主先提交相应实例，导出完成后恢复原窗口。`clear` 仅清理图元及纹理，替换拓扑使用 `setGraph`，卸载时调用 `destroy`。
- `rectangles` 使用稳定的分块键和行顺序时，等长更新只将变更行的新旧矩形计入重绘范围。相机不变时会对相交块继续按行裁剪。在 WebGPU 模式下，支持顶点存储缓冲区的设备按原画家顺序批量读取图元，单个绑定最多容纳 262,144 个图元，超出时自动分段。其他设备沿用实例管线。

### 自由绘画与擦除

与 [白板示例](../examples/whiteboard/renderer.js) 一样，静态画面和正在编辑的内容分开合成。自定义场景用同一套 Rust 笔刷及 wgpu 管线绘制两层，不需要接入 Excalidraw 的绘图组件。

连续平移和滚轮缩放可给 `draw` 传入 `interacting: true`，将预览直接绘入表面，跳过局部更新缓存的整屏复制或贴图。同一手势内复用已有的密集笔迹纹理，大幅缩放时预览笔宽会暂随倍率变化。像素比或图元发生变化时仍按需重建。停止后用相同视口再次调用 `draw`，省略 interacting，恢复精确笔宽和局部更新缓存。`exportImage` 始终按实际倍率绘制。

- 在世界坐标容器中挂载 `scene.canvas` 并调用 `draw` 后，选择画笔时可提前调用 `prepareInk()`。同一编辑器只分配一个透明的交互表面，使用主场景选定的后端。预热未完成或无法创建该表面时，SDK 仍可将预览放进主场景。
- 按下时调用 `appendInk([x, y], style, requestDraw)`。style 包含颜色、笔宽、线型、笔刷和种子，requestDraw 是请求主画布下一帧的回调。移动时每帧只调用 `appendInk(newXY)`，不要重复上传上一帧的点。坐标按世界单位传入。写实画笔直接追加线段，马克笔和手绘笔只在影响收笔的弧长窗口内重新采样。
- 取消时调用 `endInk()` 立即清除。提交时先调用 `endInk(true)`，再按原始记录写入 `setInk` 并调用 `draw`，交互层将在主场景呈现时移除。预览不进入空间索引或存档。销毁场景会一并回收预览设备。

- 对象橡皮用 `eraseInkObjects(xy, zoom)` 逐帧提交轨迹。按下时传一个坐标对，移动时携带上一帧末点。Rust 每隔最多 6 个屏幕像素查询最上层笔迹，返回世界坐标和键。空白处的键为 null，宿主可与其他类型的图形按层级合并，松开后统一删除。
- 通过 `scene.setInk(key, layer, xy, style)` 新增或替换一笔。坐标是扁平的局部点列，建议复用 `Float64Array`。宽高与原始 viewWidth、viewHeight 分开，rotation 为绕中心顺时针旋转的角度。颜色使用归一化 RGBA。weight 和 dash 以 CSS 像素为单位。brush 可选 realistic、marker、handdrawn，seed 用于重复生成相同手绘外观。将预览设为 `interactive: false` 可避免预览本身被命中。
- Rust 生成笔刷实例并索引可交互的笔迹。用 `hitInk(x,y,radius)` 取得最上层键，半径默认为 6 个世界坐标单位。`queryInk({left,top,right,bottom}, percent)` 返回达到覆盖百分比且与可见中心线相交的键，默认 20%。输入都是世界坐标，宿主负责处理点击、Shift 和菜单。
- `eraseInk(xy, diameter, zoom)` 接收世界坐标点列、橡皮屏幕直径和当前倍率，返回按业务键分组的新增缺口。连续帧应带上前一帧末点。宿主合并缺口，按原始弧长百万分比将扁平的 `[起点,终点,...]` 回传到 `setInk` 的 cuts。可整笔调用 `remove(key)`，或在取消时重交原记录。查询本身不会删除原件。
- 建组调用 `groupInk(keys, outline, schedule)`，outline 可传 RGBA 边界色。移动时只提交 `shiftInk(dx,dy)`，偏移相对于起点。返回 true 表示已交给合成层，不需要为本次位移重新请求主画布绘制。Rust 对点选、框选和擦除使用相同的逆向偏移。完成或取消时调用 `groupInk([])`，只有确认后才更新持久坐标。
- GPU 可复用一组图层连续且移动状态相同的密集笔迹纹理，预算为八百万物理像素。只在主画布挂载于世界坐标容器时传入 schedule 回调。回调需要合并到宿主的下一帧，建组时仅请求绘制，选区快照就绪后再请求一次。此时位于最上层或最底层且完整可见的选区可使用同一设备生成的透明快照，在主画布相应位置插入临时合成层。选区截取和拖动期间的主场景也直接绘入表面，结束后首次稳定绘制才恢复局部更新缓存。笔迹变更、倍率或像素比变化、导出和结束拖动都会释放快照。其余情况用着色器按原层序平移。
- 重建文字和图标图集可以调用 `clear({ keepInk: true })`。普通 `clear()` 移除所有图元。无论选择 WebGPU 还是 WebGL2 均使用同一套接口。
