import { defineComponent, h, onBeforeUnmount, onMounted, ref, toRaw, watch } from "vue";
import { bindCanvas } from "rust-canvas-engine/binding";

export const RustCanvas = defineComponent({
  name: "RustCanvas",
  props: {
    nodes: Array,
    edges: Array,
    renderer: String,
    interactive: { type: Boolean, default: true },
    fitView: { type: Boolean, default: true },
    padding: Number,
    ariaLabel: String,
  },
  emits: [
    "ready",
    "nodesChange",
    "edgesChange",
    "update:nodes",
    "update:edges",
    "nodeMove",
    "selectionChange",
    "error",
  ],
  setup(props, { emit, expose }) {
    const host = ref(null);
    let binding;
    expose({ getFlow: () => binding?.getFlow() });
    function mount() {
      binding?.destroy();
      binding = bindCanvas(
        host.value,
        { ...props, nodes: toRaw(props.nodes), edges: toRaw(props.edges) },
        {
          onReady: (instance) => emit("ready", instance),
          onNodesChange(next) {
            emit("update:nodes", next);
            emit("nodesChange", next);
          },
          onEdgesChange(next) {
            emit("update:edges", next);
            emit("edgesChange", next);
          },
          onNodeMove: (id, position) => emit("nodeMove", id, position),
          onSelectionChange: (id) => emit("selectionChange", id),
          onError: (error) => emit("error", error),
        },
      );
    }
    onMounted(mount);
    onBeforeUnmount(() => {
      binding?.destroy();
      binding = undefined;
    });
    watch(
      () => [props.renderer, props.interactive, props.fitView, props.padding, props.ariaLabel],
      () => {
        if (host.value) mount();
      },
    );
    watch(
      () => [props.nodes, props.edges],
      ([nodes, edges], [oldNodes, oldEdges]) =>
        binding?.update(toRaw(nodes), toRaw(edges), nodes === oldNodes && edges === oldEdges),
      { deep: true },
    );
    return () => h("div", { ref: host, style: { width: "100%", height: "100%" } });
  },
});
