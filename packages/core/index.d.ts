export type FlowId = string | number;
export type NodeKind = "trigger" | "action" | "ai" | "logic" | "output" | "note";
export interface Point {
  x: number;
  y: number;
}
export interface Viewport extends Point {
  zoom: number;
}
export interface FlowPort {
  id: string;
  direction: "input" | "output";
  side: "left" | "right" | "top" | "bottom";
  offset: number;
  dataType?: string | null;
  maxConnections?: number | null;
}
export interface FlowNodeData {
  label?: string;
  [key: string]: unknown;
}
export type FlowNode = {
  id: FlowId;
  kind?: NodeKind;
  detail?: string;
  position: Point;
  size?: { width: number; height: number };
  style?: {
    badge?: string | null;
    category?: string | null;
    accent?: number | null;
    tint?: number | null;
  };
  ports?: FlowPort[];
} & (
  | { title: string; data?: FlowNodeData }
  | { title?: string; data: FlowNodeData & { label: string } }
);
export interface FlowEdge {
  id?: FlowId;
  source: FlowId;
  target: FlowId;
  sourcePort?: string;
  targetPort?: string;
  label?: string | null;
}
export interface FlowGraph {
  nodes: FlowNode[];
  edges?: FlowEdge[];
}
export type FlowRenderer = "webgpu" | "canvas2d";
export interface FlowOptions extends Partial<FlowGraph> {
  renderer?: "auto" | FlowRenderer;
  fitView?: boolean;
  padding?: number;
  interactive?: boolean;
  ariaLabel?: string;
  signal?: AbortSignal;
  onNodesChange?(nodes: FlowNode[]): void;
  onEdgesChange?(edges: FlowEdge[]): void;
  onNodeMove?(id: FlowId, position: Point): void;
  onSelectionChange?(id: FlowId | null): void;
  onError?(error: Error): void;
}
export interface FlowInstance {
  readonly canvas: HTMLCanvasElement;
  readonly renderer: FlowRenderer;
  getGraph(): Required<FlowGraph>;
  setGraph(graph: FlowGraph, options?: { fitView?: boolean }): void;
  moveNode(id: FlowId, position: Point): void;
  addNode(node: FlowNode): void;
  addEdge(edge: FlowEdge): void;
  removeNode(id: FlowId): boolean;
  removeEdge(id: FlowId): boolean;
  getViewport(): Viewport;
  setViewport(viewport: Viewport): void;
  fitView(): void;
  zoomBy(factor: number, anchor?: Point): void;
  panBy(dx: number, dy: number): void;
  destroy(): void;
}
export function createFlow(container: HTMLElement, options?: FlowOptions): Promise<FlowInstance>;
export function createFlow(options: FlowOptions & { container: HTMLElement }): Promise<FlowInstance>;
