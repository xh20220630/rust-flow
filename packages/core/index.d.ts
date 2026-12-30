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

/** 已上传的纹理句柄，仅在当前场景及当前图集生命周期内有效。 */
export interface GpuTile { readonly width: number; readonly height: number; readonly page: number }
/** 点列使用局部坐标，画笔宽度和虚线以屏幕像素计，旋转角度以中心为原点。 */
export interface InkStyle {
  x?: number; y?: number; width?: number; height?: number; viewWidth?: number; viewHeight?: number;
  rotation?: number; color: [number,number,number,number]; weight?: number; dash?: number[];
  brush?: "realistic" | "marker" | "handdrawn"; seed?: number; interactive?: boolean;
  /** [起点,终点,...]，按原笔迹弧长的百万分比保存。 */
  cuts?: ArrayLike<number>;
}
/** 宿主按稳定键增量更新图元，层级从小到大，同层按插入顺序绘制。 */
export interface CanvasScene {
  readonly canvas: HTMLCanvasElement;
  readonly renderer: "webgpu" | "webgl2";
  /** 以世界坐标设置节点 [编号,左,上,右,下] 和边 [编号,起点,终点,折点左,上,右,下]，无折点使用 1,1,0,0。 */
  setGraph(nodes: ArrayLike<number>, edges?: ArrayLike<number>): Uint32Array;
  updateNodes(nodes: ArrayLike<number>): void;
  /** 预览批量移动，仅更新关联端点。 */
  previewNodes(nodes: ArrayLike<number>): void;
  /** 结束预览，在 flushGraph 前统一计算端口与待避障边。 */
  finishMoves(): void;
  updateEdges(edges: ArrayLike<number>): void;
  removeGraph(nodes: Iterable<number>, edges: Iterable<number>): void;
  /** 批量完成重排，返回需重新计算走线的边。 */
  flushGraph(): Uint32Array;
  /** 返回两组 [x,y,方向x,方向y]。 */
  ports(id: number): Float32Array;
  /** 节点局部命中区 [子编号,左,上,右,下]。 */
  setParts(id: number, parts: ArrayLike<number>): void;
  /** path 的键与端口标签世界矩形 [左,上,右,下]。 */
  setRoute(id: number, key?: unknown, labels?: ArrayLike<number>): void;
  queryRect(rect: { left:number; top:number; right:number; bottom:number }, ratio?:number, edges?:boolean): Uint32Array;
  hitTest(x: number, y: number, radius?: number): {kind:"node"|"edge"; id:number; part:number} | null;
  /** 按设备邻接表查询选区或区域内部的连线，忽略未知设备及重复编号。 */
  internalEdges(ids: Iterable<number>): Uint32Array;
  setSelection(ids: Iterable<number>): Uint32Array;
  beginDrag(id:number, x:number, y:number): boolean;
  dragTo(x:number, y:number, end?:boolean): Point | null;
  panBy(view:Viewport, dx:number, dy:number): Viewport;
  zoomAt(view:Viewport, x:number, y:number, zoom:number): Viewport;
  drawText(key:unknown, layer:number, text:string, style:Point & {font:string; color:string; width:number; height:number; density?:number; dx?:[number,number]; dy?:[number,number]; opacity?:number}): void;
  exportImage(view:Viewport & {width:number; height:number; dpr?:number}): HTMLCanvasElement;
  /** 相同键复用既有图片，paint 不参与连续帧绘制。 */
  texture(key: unknown, width: number, height: number, paint: (ctx: CanvasRenderingContext2D) => void, density?: number): GpuTile;
  /** dx 和 dy 是从左上角分别指向右上角和左下角的世界坐标向量。 */
  sprite(key: unknown, layer: number, tile: GpuTile, placement: Point & { dx?: [number,number]; dy?: [number,number]; opacity?: number }): void;
  /** 每行 [左,上,宽,高]，描边宽度以 CSS 像素表示。 */
  rectangles(key:unknown, layer:number, rows:Float32Array, style:{ fill:number[]; stroke:number[]; width?:number }):void;
  /** 颜色为归一化的 RGBA 分量。路径支持直线、折线及三次曲线。 */
  path(key: unknown, layer: number, segments: Array<{ start: Point; end: Point; control1?: Point; control2?: Point }>,
    style: { color: [number,number,number,number]; width: number; dash?: number[] }): void;
  /** 连续相机操作可传 interacting，停止后按最终倍率再提交正常帧。表面暂时不可用时返回 null。 */
  draw(view: Viewport & { width: number; height: number; dpr?: number; interacting?: boolean }): { geometryBytes: number; instances: number } | null;
  remove(key: unknown): void;
  /** 只在内容或位置改变时提交一笔。xy 是扁平的 [x,y,...]。 */
  setInk(key: unknown, layer: number, xy: ArrayLike<number>, style: InkStyle): void;
  /** 在启用画笔时预热交互表面。资源不足时通过主场景预览。 */
  prepareInk(): Promise<boolean>;
  /** 第一次传入笔刷和主场景重绘回调，后续仅提交新采样的世界坐标。 */
  appendInk(xy: ArrayLike<number>, style?: Pick<InkStyle, "color" | "weight" | "dash" | "brush" | "seed">, requestDraw?: () => void): void;
  /** 取消立即撤下，正常完成可等待主画布下一帧接管。 */
  endInk(afterDraw?: boolean): void;
  /** 返回最上层命中的键，半径使用世界单位。 */
  hitInk(x: number, y: number, radius?: number): unknown | null;
  /** 返回覆盖率达到指定百分比且可见中心线相交的笔迹。 */
  queryInk(rect: {left:number; top:number; right:number; bottom:number}, percent?: number): unknown[];
  /** 沿世界坐标轨迹扫擦，返回增量缺口，不修改已提交数据。 */
  eraseInk(xy: ArrayLike<number>, diameter: number, zoom: number): Map<unknown, [number,number][]>;
  /** 对象橡皮按屏幕间距采样，返回世界坐标与最上层笔迹，空白位置的 key 为 null。 */
  eraseInkObjects(xy: ArrayLike<number>, zoom: number): Array<{ x: number; y: number; key: unknown | null }>;
  /** 空集合结束临时移动。可传 RGBA 边界和请求下一帧的回调。画布处于世界坐标层时传回调可复用 GPU 选区快照。 */
  groupInk(keys: Iterable<unknown>, outline?: number[], schedule?: () => void): void;
  /** 设置当前选区相对于起点的世界坐标偏移。返回 true 表示合成层已移动，无需单独触发主场景重绘。 */
  shiftInk(x: number, y: number): boolean;
  clear(options?: {keepInk?: boolean}): void;
  destroy(): void;
}
/** 自定义场景默认自动选择后端。宿主将返回的 canvas 挂入所属文档并负责帧调度。 */
export declare function createScene(options?: { ownerDocument?: Document; renderer?: "auto" | CanvasScene["renderer"]; signal?: AbortSignal }): Promise<CanvasScene>;
/** 保留显式 WebGPU 入口的精确后端类型。 */
export interface GpuScene extends CanvasScene { readonly renderer: "webgpu" }
/** 显式选择 WebGPU。无可用设备或初始化失败时拒绝，由应用决定兼容策略。 */
export declare function createGpuScene(canvas: HTMLCanvasElement, options?: { signal?: AbortSignal }): Promise<GpuScene>;

/** 兼容渲染器由宿主驱动，结束时必须调用 free 释放 WASM 对象。 */
export interface Canvas2DRenderer {
  load(json: string): void;
  move_node(id: number, x: number, y: number): void;
  resize(width: number, height: number, scale: number): void;
  set_viewport(x: number, y: number, zoom: number): void;
  draw(): void;
  free(): void;
}
/** 在没有 WebGPU 的环境用相同的 WASM 生成图形指令。 */
export declare function createCanvas2DRenderer(context: CanvasRenderingContext2D, options?: { signal?: AbortSignal }): Promise<Canvas2DRenderer>;
