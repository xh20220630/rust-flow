import { createFlow } from "./index.js";

// 等待 WASM 期间只保留最新的图，卸载时取消后续挂载。
export function bindCanvas(host, options, events) {
  const controller = new AbortController();
  let flow,
    nodes = options.nodes,
    edges = options.edges;
  let emittedNodes, emittedEdges;
  let firstGraph = true;
  let ready = false;

  function apply() {
    if (!flow) return;
    try {
      flow.setGraph({ nodes: nodes ?? [], edges }, { fitView: firstGraph && options.fitView !== false });
      if (nodes?.length) firstGraph = false;
    } catch (error) {
      events.onError(error);
      return;
    }
    if (!ready) {
      ready = true;
      events.onReady(flow);
    }
  }

  createFlow(host, {
    renderer: options.renderer,
    interactive: options.interactive,
    padding: options.padding,
    ariaLabel: options.ariaLabel,
    fitView: false,
    signal: controller.signal,
    onNodeMove: events.onNodeMove,
    onSelectionChange: events.onSelectionChange,
    onError: events.onError,
    onNodesChange(next) {
      emittedNodes = next;
      events.onNodesChange(next);
    },
    onEdgesChange(next) {
      emittedEdges = next;
      events.onEdgesChange(next);
    },
  })
    .then((instance) => {
      if (controller.signal.aborted) return;
      flow = instance;
      apply();
    })
    .catch((error) => {
      if (!controller.signal.aborted) events.onError(error);
    });

  return {
    getFlow: () => flow,
    update(nextNodes, nextEdges, nested = false) {
      // v-model 和 setState 回传同一份快照时，保留当前选择和 Rust 增量场景。
      const changed =
        nested ||
        (nextNodes !== nodes && (nextNodes === undefined || nextNodes !== emittedNodes)) ||
        (nextEdges !== edges && (nextEdges === undefined || nextEdges !== emittedEdges));
      nodes = nextNodes;
      edges = nextEdges;
      emittedNodes = emittedEdges = undefined;
      if (changed) apply();
    },
    destroy() {
      controller.abort();
      flow = undefined;
    },
  };
}
