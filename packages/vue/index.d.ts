import type { DefineComponent } from "vue";
import type { FlowNode, FlowEdge } from "rust-canvas-engine";
import type { FlowInstance, FlowOptions } from "rust-canvas-engine";
export type {
  FlowId,
  FlowNode,
  FlowNodeData,
  FlowEdge,
  FlowGraph,
  FlowPort,
  FlowRenderer,
  FlowInstance,
  FlowOptions,
  NodeKind,
  Point,
  Viewport,
} from "rust-canvas-engine";

export interface RustCanvasHandle {
  getFlow(): FlowInstance | undefined;
}

export interface RustCanvasProps extends Omit<FlowOptions, "signal"> {
  onReady?(flow: FlowInstance): void;
  "onUpdate:nodes"?: (nodes: FlowNode[]) => void;
  "onUpdate:edges"?: (edges: FlowEdge[]) => void;
}

export const RustCanvas: DefineComponent<RustCanvasProps, RustCanvasHandle>;
