import { useState } from "react";
import {
  RustCanvas,
  type FlowNode,
  type FlowEdge,
  type FlowInstance,
  type FlowRenderer,
} from "rust-canvas-engine-react";
import { initialGraph, followUp, link } from "./graph";

export function ReactCanvas() {
  const [nodes, setNodes] = useState<FlowNode[]>(() => initialGraph().nodes);
  const [edges, setEdges] = useState<FlowEdge[]>(() => initialGraph().edges);
  const [flow, setFlow] = useState<FlowInstance>();
  const [backend, setBackend] = useState<"auto" | FlowRenderer>("auto");
  const [status, setStatus] = useState("初始化中");
  const added = nodes.some((node) => node.id === followUp.id);

  function toggle() {
    if (!flow) return;
    if (added) flow.removeNode(followUp.id);
    else {
      flow.addNode(followUp);
      flow.addEdge(link);
    }
    flow.fitView();
  }

  return (
    <>
      <header>
        <h2>React</h2>
        <span>
          {nodes.length} 个节点 · {edges.length} 条连线
        </span>
        <select
          aria-label="React 渲染器"
          value={backend}
          onChange={(event) => {
            setFlow(undefined);
            setBackend(event.target.value as typeof backend);
          }}
        >
          <option value="auto">自动选择</option>
          <option value="webgpu">WebGPU</option>
          <option value="canvas2d">Canvas 2D</option>
        </select>
        <button disabled={!flow} onClick={() => flow?.fitView()}>
          适应画布
        </button>
        <button disabled={!flow} onClick={toggle}>
          {added ? "移除回访" : "添加回访"}
        </button>
      </header>
      <RustCanvas
        className="surface"
        nodes={nodes}
        edges={edges}
        renderer={backend}
        onNodesChange={setNodes}
        onEdgesChange={setEdges}
        onReady={(instance) => {
          setFlow(instance);
          setStatus("就绪");
        }}
        onNodeMove={(id) => setStatus("已移动 " + id)}
        onError={(error) => setStatus(error.message)}
      />
      <footer>
        <code>rust-canvas-engine-react</code>
        <output>
          {flow?.renderer} · {status}
        </output>
      </footer>
    </>
  );
}
