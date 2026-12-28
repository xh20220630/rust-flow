import { createFlow, type FlowGraph, type FlowInstance, type FlowOptions } from "rust-canvas-engine";

const graph: FlowGraph = {
  nodes: [
    {
      id: "new",
      kind: "trigger",
      title: "收到工单",
      detail: "汇总客户反馈",
      position: { x: 0, y: 115 },
    },
    {
      id: "tag",
      kind: "ai",
      title: "识别问题",
      detail: "分析意图与紧急程度",
      position: { x: 298, y: 115 },
    },
    {
      id: "check",
      kind: "logic",
      title: "需要人工处理？",
      detail: "按置信度分流",
      position: { x: 596, y: 115 },
    },
    {
      id: "human",
      kind: "action",
      title: "分配客服",
      detail: "进入人工处理队列",
      position: { x: 926, y: 0 },
    },
    {
      id: "bot",
      kind: "output",
      title: "自动回复",
      detail: "发送知识库解答",
      position: { x: 926, y: 230 },
    },
  ],
  edges: [
    { source: "new", target: "tag" },
    { source: "tag", target: "check" },
    { source: "check", target: "human", label: "是" },
    { source: "check", target: "bot", label: "否" },
  ],
};

const host = document.querySelector<HTMLElement>("#flow")!;
const status = document.querySelector<HTMLElement>("#status")!;
const picker = document.querySelector<HTMLSelectElement>("#backend")!;
const percent = document.querySelector<HTMLElement>("#zoom")!;
let flow: FlowInstance | undefined;
let current = graph;
function zoom() {
  percent.textContent = flow ? Math.round(flow.getViewport().zoom * 100) + "%" : "";
}
function report(error: unknown) {
  status.textContent = String(error);
}

async function start() {
  picker.disabled = true;
  current = flow?.getGraph() ?? current;
  flow?.destroy();
  flow = undefined;
  try {
    flow = await createFlow(host, {
      ...current,
      renderer: picker.value as FlowOptions["renderer"],
      onError: report,
      onNodeMove(id, position) {
        const title = current.nodes.find((n) => n.id === id)?.title;
        status.textContent =
          title + " 已移动到 (" + Math.round(position.x) + ", " + Math.round(position.y) + ")";
      },
    });
    flow.canvas.addEventListener("wheel", zoom, { passive: true });
    status.textContent =
      (flow.renderer === "webgpu" ? "WebGPU" : "Canvas 2D") +
      " · " +
      current.nodes.length +
      " 个节点 · " +
      current.edges!.length +
      " 条连线";
  } catch (error) {
    report(error);
  } finally {
    picker.disabled = false;
    zoom();
  }
}
picker.onchange = start;
document.querySelector<HTMLButtonElement>("#in")!.onclick = () => {
  flow?.zoomBy(1.25);
  zoom();
};
document.querySelector<HTMLButtonElement>("#out")!.onclick = () => {
  flow?.zoomBy(0.8);
  zoom();
};
document.querySelector<HTMLButtonElement>("#fit")!.onclick = () => {
  flow?.fitView();
  zoom();
};
void start();
