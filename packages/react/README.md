# rust-canvas-engine-react

React 18 和 19 的流程图组件。宿主提供 React 与 React DOM。预编译 Rust WASM 随核心包交付，无需安装 Rust、配置 WASM 插件或引入额外样式。

在已有 React 和 React DOM 的项目中安装。核心引擎会作为依赖自动安装。

```sh
npm install rust-canvas-engine-react
```

```tsx
import { useState } from "react";
import { RustCanvas, type FlowNode, type FlowEdge } from "rust-canvas-engine-react";

export default function App() {
  const [nodes, setNodes] = useState<FlowNode[]>([
    { id: "a", position: { x: 0, y: 0 }, data: { label: "收到订单" } },
    { id: "b", position: { x: 320, y: 0 }, title: "分配客服" },
  ]);
  const [edges, setEdges] = useState<FlowEdge[]>([{ id: "e1", source: "a", target: "b" }]);

  return <RustCanvas style={{ height: 480 }} renderer="auto"
    nodes={nodes} edges={edges}
    onNodesChange={setNodes} onEdgesChange={setEdges}
    onReady={flow => flow.fitView()} onError={console.error} />;
}
```

组件默认填满父容器。通过 `onReady` 或 `ref.current?.getFlow()` 访问实例。用新数组更新数据，保留平移和缩放。拖动结束、调用实例增删或移动方法时回传完整的新数组。传入属性以及直接调用 `setGraph` 不触发回传。可以用 `onNodeMove`、`onSelectionChange` 监听交互。

`renderer` 可选 `auto`、`webgpu`、`canvas2d`。更改后端或挂载配置会重新创建画布。卸载自动释放资源，支持 StrictMode 和服务端导入。仅支持内置流程节点，当前连线由数据或实例方法管理。
