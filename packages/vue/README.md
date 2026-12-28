# rust-canvas-engine-vue

Vue 3.3 及以上的流程图组件。宿主提供 Vue。预编译 Rust WASM 随核心包交付，无需安装 Rust、配置 WASM 插件或引入额外样式。

在已有 Vue 3 的项目中安装。核心引擎会作为依赖自动安装。

```sh
npm install rust-canvas-engine-vue
```

```vue
<script setup lang="ts">
import { ref } from "vue";
import { RustCanvas, type FlowNode, type FlowEdge } from "rust-canvas-engine-vue";

const nodes = ref<FlowNode[]>([
  { id: "a", position: { x: 0, y: 0 }, data: { label: "收到订单" } },
  { id: "b", position: { x: 320, y: 0 }, title: "分配客服" },
]);
const edges = ref<FlowEdge[]>([{ id: "e1", source: "a", target: "b" }]);
</script>

<template>
  <RustCanvas style="height: 480px" renderer="auto"
    v-model:nodes="nodes" v-model:edges="edges"
    @ready="flow => flow.fitView()" @error="console.error" />
</template>
```

组件默认填满父容器。通过 `@ready` 或组件引用的 `getFlow()` 访问实例。拖动结束、调用实例增删或移动方法时回传完整的新数组。传入属性以及直接调用 `setGraph` 不触发回传。也可以监听 `@nodes-change`、`@edges-change`、`@node-move` 和 `@selection-change`。

`renderer` 可选 `auto`、`webgpu`、`canvas2d`。更改后端或挂载配置会重新创建画布，卸载自动释放资源。仅支持内置流程节点，当前连线由数据或实例方法管理。
