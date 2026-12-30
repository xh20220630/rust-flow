# rust-canvas-engine

把 Rust 流程图引擎嵌入网页。提供 ESM 模块、TypeScript 声明和预编译 WASM。无运行时 npm 依赖，无需全局脚本、额外 CSS、Rust 工具链或 WASM 加载插件。

## 安装

```sh
npm install rust-canvas-engine
```

0.1.1 保留了 0.1.0 的双参数调用方式，也支持下面的对象参数写法。

## 用法

给容器设置实际高度，例如 `<div id="flow" style="height:480px"></div>`。在浏览器中执行以下代码。

```js
import { createFlow } from "rust-canvas-engine";

const flow = await createFlow(document.getElementById("flow"), {
  nodes: [
    { id: "start", kind: "trigger", title: "收到反馈", position: { x: 0, y: 0 } },
    { id: "reply", kind: "action", title: "回复客户", position: { x: 340, y: 0 } }
  ],
  edges: [{ source: "start", target: "reply" }],
  onNodeMove(id, position) { console.log(id, position); }
});

flow.moveNode("reply", { x: 360, y: 80 });
flow.fitView();
```

使用 React 或 Vue 时在组件挂载后创建实例，卸载时调用 `flow.destroy()`。如果挂载过程可能被打断，可以传入 `signal: controller.signal`，卸载时调用 `controller.abort()` 并处理 `AbortError`。支持服务端导入，创建实例需要浏览器 DOM。

0.1.1 也支持对象参数和增删操作。以下代码展示另一种初始化方式，每个容器同时只能挂载一个实例。

```js
const flow = await createFlow({ container: document.getElementById("flow"), renderer: "auto" });
flow.addNode({ id: "a", position: { x: 100, y: 100 }, data: { label: "收到订单" } });
flow.addNode({ id: "b", position: { x: 420, y: 100 }, title: "审核订单" });
flow.addEdge({ id: "review", source: "a", target: "b" });
flow.fitView();
```

React 和 Vue 的独立包分别为 `rust-canvas-engine-react`、`rust-canvas-engine-vue`。

## 数据与交互

- 节点标题优先使用 `title`，也可提供 `data.label`。`data` 应为可序列化的 JSON 对象，保留在 JS 快照中。
- `addNode`、`addEdge`、`removeNode(id)`、`removeEdge(id)` 变更图结构并保留视口。删除节点同时移除关联边。按 ID 移除边需要提供边 ID。批量更新优先调用一次 `setGraph`，逐条增删会重新载图。
- `onNodesChange` 和 `onEdgesChange` 回传变更后的完整数组，适合框架双向绑定。节点拖动在结束时回传一次。外部调用 `setGraph` 不回传，避免更新循环。

- 节点 `id` 可用非空字符串或安全整数。`kind` 支持 `trigger`、`action`、`ai`、`logic`、`output`、`note`。默认尺寸 224 × 92。位置为世界坐标下的左上角。
- 默认从 `out` 连到 `in`。也可定义 `ports` 并在边上指定 `sourcePort` 和 `targetPort`。连接由 Rust 校验。当前支持内置卡片和样式覆盖，不加载 Studio 的自定义模板、图片资产或编辑器工具栏。
- `getGraph()` 获取独立快照。`setGraph({ nodes, edges })` 批量替换并适配视口。第二个参数传 `{ fitView: false }` 可保留视口。更新单个节点位置使用 `moveNode(id, { x, y })`。
- 拖动节点或空白处、滚轮缩放。设置 `interactive: false` 关闭内置交互。`onNodeMove` 在用户拖动结束后触发。`onSelectionChange` 返回节点 ID，取消选择时为 `null`。
- `fitView()`、`zoomBy(factor, anchor?)`、`panBy(dx, dy)`、`setViewport({ x, y, zoom })`、`getViewport()` 控制视口。锚点和平移量以画布内的 CSS 像素计，缩放范围 0.05 至 3。
- 默认 `renderer: "auto"` 优先使用 WebGPU，初始化不可用时切换到 Canvas 2D。可显式指定 `"canvas2d"` 或 `"webgpu"`。通过 `flow.renderer` 读取实际后端。WebGPU 需 HTTPS 或本机安全上下文。两个后端均需要浏览器支持 WebAssembly。严格 CSP 需允许 WASM 编译。
- 创建失败时 Promise 会拒绝。绘制错误交给 `onError(error)`。完整类型见 `index.d.ts`。

## 自定义拓扑场景

设备、端口和连线由宿主定义时，调用 `await createScene({ ownerDocument, signal })`，挂载返回的 `scene.canvas`，用 `scene.renderer` 查看实际后端。默认优先使用 WebGPU，非安全上下文或 WebGPU 初始化失败时改用 WebGL2。自定义拓扑要求至少有一种 GPU 后端可用。离屏 Canvas 2D 只负责制作图集和导出快照。两种模式共用 Rust WASM 的图元、命中、拖动、视口和导出接口。宿主负责提交图元和调用 `draw`，离开时取消 `signal` 或调用 `destroy()` 并移除画布。

可用 `renderer` 显式指定 `"webgl2"` 或 `"webgpu"`。已有画布且要求只使用 WebGPU 时仍可调用 `createGpuScene(canvas, { signal })`。显式指定的后端初始化失败会拒绝 Promise。

### 自由绘画

`setInk(key, layer, xy, style)` 同时更新显示和空间索引，`xy` 是局部坐标交替排列的点列。实时预览可设 `interactive: false`。命中调用 `hitInk`，框选调用 `queryInk`，局部擦除用 `eraseInk` 查询弧长区间，再由宿主保留撤销历史并写回 `cuts`。批量平移用 `groupInk` 选中一组键，每帧传给 `shiftInk` 相对起点的绝对位移，结束时调用 `groupInk([])` 并提交最终位置。参数与单位见 `InkStyle` 和仓库的 `docs/web-sdk.md`。
