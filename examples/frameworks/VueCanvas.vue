<script setup lang="ts">
import { computed, ref, shallowRef } from "vue";
import {
  RustCanvas,
  type FlowNode,
  type FlowEdge,
  type FlowInstance,
  type FlowRenderer,
} from "rust-canvas-engine-vue";
import { initialGraph, followUp, link } from "./graph";

const graph = initialGraph();
const nodes = ref<FlowNode[]>(graph.nodes);
const edges = ref<FlowEdge[]>(graph.edges);
const flow = shallowRef<FlowInstance>();
const backend = ref<"auto" | FlowRenderer>("auto");
const status = ref("初始化中");
const added = computed(() => nodes.value.some((node) => node.id === followUp.id));

function toggle() {
  if (!flow.value) return;
  if (added.value) flow.value.removeNode(followUp.id);
  else {
    flow.value.addNode(followUp);
    flow.value.addEdge(link);
  }
  flow.value.fitView();
}
</script>

<template>
  <header>
    <h2>Vue</h2>
    <span>{{ nodes.length }} 个节点 · {{ edges.length }} 条连线</span>
    <select aria-label="Vue 渲染器" v-model="backend" @change="flow = undefined">
      <option value="auto">自动选择</option>
      <option value="webgpu">WebGPU</option>
      <option value="canvas2d">Canvas 2D</option>
    </select>
    <button :disabled="!flow" @click="flow?.fitView()">适应画布</button>
    <button :disabled="!flow" @click="toggle">{{ added ? "移除回访" : "添加回访" }}</button>
  </header>
  <RustCanvas
    class="surface"
    v-model:nodes="nodes"
    v-model:edges="edges"
    :renderer="backend"
    @ready="
      (instance) => {
        flow = instance;
        status = '就绪';
      }
    "
    @node-move="(id) => (status = '已移动 ' + id)"
    @error="(error) => (status = error.message)"
  />
  <footer>
    <code>rust-canvas-engine-vue</code><output>{{ flow?.renderer }} · {{ status }}</output>
  </footer>
</template>
