import type { CSSProperties, ForwardRefExoticComponent, RefAttributes } from "react";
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
  id?: string;
  className?: string;
  style?: CSSProperties;
}

export const RustCanvas: ForwardRefExoticComponent<RustCanvasProps & RefAttributes<RustCanvasHandle>>;
