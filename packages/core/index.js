import { bindScene } from "./scene.js";

let runtime;
const mounted = new WeakSet();

async function loadEngine() {
  const { default: init, binary, CanvasEngine, GpuScene } = await import("./engine.js");
  await init({ module_or_path: decode(binary) });
  return { CanvasEngine, GpuScene };
}

/** 内置卡片和自定义场景共用一次 WASM 编译，失败后允许重试。 */
function loadRuntime() {
  return runtime ??= loadEngine().catch(error => {
    runtime = undefined;
    throw error;
  });
}

/** 提供共用同一 WASM 运行时的 2D 兼容绘制入口，宿主无需访问包的私有生成文件。 */
export async function createCanvas2DRenderer(context, { signal } = {}) {
  signal?.throwIfAborted();
  const { CanvasEngine } = await loadRuntime();
  signal?.throwIfAborted();
  return new CanvasEngine(context);
}

/** 为保留自有交互与样式的编辑器创建透明 WebGPU 图层。宿主负责尺寸、帧调度与释放。 */
export async function createGpuScene(canvas, { signal } = {}) {
  signal?.throwIfAborted();
  if (!canvas?.getContext) throw new TypeError("需要 HTMLCanvasElement");
  if (!globalThis.navigator?.gpu) throw new Error("当前环境未提供 WebGPU");
  const { GpuScene } = await loadRuntime();
  signal?.throwIfAborted();
  const gpu = await GpuScene.create(canvas, false);
  return attachScene(canvas, gpu, signal);
}

/**
 * 为自定义拓扑选择 GPU 后端。仅 SDK 判断安全上下文。auto 在无法使用 WebGPU 时
 * 换一张画布申请 WebGL2，避免复用已经绑定了 webgpu 上下文的画布。
 * 显式指定的后端、取消请求和 WASM 加载失败均向调用方报告，不触发自动重试。
 */
export async function createScene({ ownerDocument = globalThis.document, renderer = "auto", signal } = {}) {
  signal?.throwIfAborted();
  if (!ownerDocument?.createElement) throw new TypeError("需要画布所属的 Document");
  if (!["auto", "webgpu", "webgl2"].includes(renderer)) throw new TypeError("未知的渲染后端");
  if (renderer === "webgpu") return createGpuScene(ownerDocument.createElement("canvas"), { signal });
  const { GpuScene } = await loadRuntime();
  signal?.throwIfAborted();
  if (renderer === "auto" && globalThis.isSecureContext !== false && globalThis.navigator?.gpu) {
    const canvas = ownerDocument.createElement("canvas");
    let gpu;
    try {
      gpu = await GpuScene.create(canvas, false);
    } catch {
      signal?.throwIfAborted();
    }
    if (gpu) return attachScene(canvas, gpu, signal);
  }
  const canvas = ownerDocument.createElement("canvas");
  let gpu;
  try {
    gpu = await GpuScene.create(canvas, true);
  } catch (error) {
    signal?.throwIfAborted();
    throw new Error("无法初始化 WebGL2，请检查浏览器图形加速设置", { cause: error });
  }
  return attachScene(canvas, gpu, signal, "webgl2");
}

/** 异步获取设备期间宿主可能已卸载。绑定失败时释放已创建的 WASM 对象。 */
function attachScene(canvas, gpu, signal, renderer) {
  try {
    signal?.throwIfAborted();
    // 交互表面仅在第一次启用画笔时分配，沿用主场景已经选定的 GPU 后端。
    return bindScene(canvas, gpu, signal, renderer, async (overlay, backend) => {
      const { GpuScene } = await loadRuntime();
      signal?.throwIfAborted();
      return GpuScene.create(overlay, backend === "webgl2");
    });
  } catch (error) {
    gpu.free();
    throw error;
  }
}

function decode(binary) {
  if (typeof Uint8Array.fromBase64 === "function") return Uint8Array.fromBase64(binary);
  const raw = atob(binary);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

function finite(value, name) {
  if (!Number.isFinite(value) || !Number.isFinite(Math.fround(value)))
    throw new TypeError("Invalid " + name);
  return value;
}

function point(value) {
  return { x: finite(value?.x, "x"), y: finite(value?.y, "y") };
}

function validId(id) {
  return Number.isSafeInteger(id) || (typeof id === "string" && id.length > 0);
}

// Rust 的 ID 为正整数。只在替换整图时分配内部编号，事件和导出始终使用调用方的 ID。
function prepare(graph) {
  if (!Array.isArray(graph?.nodes) || !Array.isArray(graph.edges ?? []))
    throw new TypeError("Expected nodes and edges arrays");
  // Vue 的响应式对象不能直接 structuredClone，先取出图中的普通数据。
  const data = {
    nodes: graph.nodes.map((node) => ({
      ...node,
      position: point(node.position),
      ...(node.data != null && { data: JSON.parse(JSON.stringify(node.data)) }),
      ...(node.size && { size: { ...node.size } }),
      ...(node.style && { style: { ...node.style } }),
      ...(node.ports && { ports: node.ports.map((port) => ({ ...port })) }),
    })),
    edges: (graph.edges ?? []).map((edge) => ({ ...edge })),
  };
  const ids = new Map();
  const nodes = data.nodes.map((node, i) => {
    if (!validId(node.id) || ids.has(node.id))
      throw new TypeError("Invalid or duplicate node id: " + node.id);
    const title = node.title ?? node.data?.label;
    if (typeof title !== "string") throw new TypeError("Expected a string title or data.label");
    if (node.renderSpec || node.template || node.stressCard != null)
      throw new TypeError("Only built-in nodes are supported");
    ids.set(node.id, i + 1);
    return {
      id: i + 1,
      kind: node.kind ?? "action",
      title,
      detail: node.detail ?? "",
      position: node.position,
      size: node.size ?? { width: 224, height: 92 },
      style: node.style,
      ports: node.ports,
    };
  });
  const edgeIds = new Set();
  const edges = data.edges.map((edge, i) => {
    if (edge.id !== undefined) {
      if (!validId(edge.id) || edgeIds.has(edge.id))
        throw new TypeError("Invalid or duplicate edge id: " + edge.id);
      edgeIds.add(edge.id);
    }
    if (!ids.has(edge.source) || !ids.has(edge.target)) throw new TypeError("Unknown edge endpoint");
    return {
      id: i + 1,
      source: ids.get(edge.source),
      target: ids.get(edge.target),
      sourcePort: edge.sourcePort ?? "out",
      targetPort: edge.targetPort ?? "in",
      label: edge.label,
    };
  });
  return { data, ids, json: JSON.stringify({ nodes, edges }) };
}

function context(canvas, settings) {
  const ctx = canvas.getContext("2d", settings);
  if (!ctx) throw new Error("Canvas 2D is unavailable");
  return ctx;
}

function failure(error) {
  return error instanceof Error ? error : new Error(String(error));
}

async function createBackend(Engine, doc, requested) {
  if (requested !== "canvas2d" && (requested === "webgpu" || navigator.gpu)) {
    const canvas = doc.createElement("canvas");
    const text = doc.createElement("canvas");
    text.width = 2048;
    text.height = 64;
    const engine = new Engine(context(text, { willReadFrequently: true }));
    try {
      if (!navigator.gpu) throw new Error("WebGPU is unavailable");
      await engine.attach(canvas);
      return { engine, canvas, renderer: "webgpu" };
    } catch (error) {
      engine.free();
      if (requested === "webgpu") throw failure(error);
    }
  }
  const canvas = doc.createElement("canvas");
  return { engine: new Engine(context(canvas)), canvas, renderer: "canvas2d" };
}

export async function createFlow(container, options = {}) {
  if (arguments.length === 1 && container?.nodeType !== 1 && container?.container) {
    ({ container, ...options } = container);
  }
  if (!container || container.nodeType !== 1 || !container.ownerDocument)
    throw new TypeError("Expected a container element");
  if (mounted.has(container)) throw new Error("A flow is already mounted on this container");
  const { renderer = "auto", signal, interactive = true, padding = 36 } = options;
  if (!["auto", "webgpu", "canvas2d"].includes(renderer)) throw new TypeError("Invalid renderer");
  if (finite(padding, "padding") < 0) throw new RangeError("Negative padding");
  signal?.throwIfAborted();
  const initial = prepare({ nodes: options.nodes ?? [], edges: options.edges });
  let backend;
  try {
    const { CanvasEngine: Engine } = await loadRuntime();
    signal?.throwIfAborted();
    backend = await createBackend(Engine, container.ownerDocument, renderer);
    signal?.throwIfAborted();
    if (mounted.has(container)) throw new Error("A flow is already mounted on this container");
    const instance = mount(container, backend, initial, { ...options, interactive, padding });
    mounted.add(container);
    return instance;
  } catch (error) {
    if (backend) {
      backend.canvas.remove();
      backend.engine.free();
    }
    throw failure(error);
  }
}

function mount(container, { engine, canvas, renderer }, initial, options) {
  const { signal, interactive, padding } = options;
  const listeners = new AbortController();
  const events = { signal: listeners.signal };
  let destroyed = false,
    width = 0,
    height = 0,
    scale = 0,
    frame = 0,
    retries = 0;
  let needsFit = options.fitView !== false,
    pointer = null;
  let { data, ids } = initial;
  engine.load(initial.json);
  canvas.style.cssText = "display:block;width:100%;height:100%;";
  canvas.setAttribute("aria-label", options.ariaLabel ?? "Flow diagram");
  canvas.dataset.renderer = renderer;
  container.appendChild(canvas);

  function check() {
    if (destroyed) throw new Error("Flow is destroyed");
  }
  function schedule() {
    if (!frame && !destroyed && width && height) frame = requestAnimationFrame(paint);
  }
  function paint() {
    frame = 0;
    if (destroyed || !width || !height) return;
    try {
      if (engine.draw()) retries = 0;
      else if (++retries < 8) schedule();
      else throw new Error("WebGPU surface is unavailable");
    } catch (error) {
      if (options.onError) options.onError(failure(error));
      else throw failure(error);
    }
  }
  function resize() {
    if (destroyed) return;
    const w = canvas.clientWidth,
      h = canvas.clientHeight;
    const dpr = Math.min(window.devicePixelRatio || 1, 4, 8192 / Math.max(1, w, h));
    if (width === w && height === h && scale === dpr) return;
    width = w;
    height = h;
    scale = dpr;
    if (!width || !height) return;
    canvas.width = Math.max(1, Math.round(width * scale));
    canvas.height = Math.max(1, Math.round(height * scale));
    engine.resize(width, height, scale);
    if (needsFit) fitView();
    schedule();
  }
  function fitView() {
    check();
    needsFit = !width || !height;
    if (!needsFit) engine.fit(padding);
    schedule();
  }
  function getViewport() {
    check();
    const [x, y, zoom] = engine.viewport();
    return { x, y, zoom };
  }
  function zoomBy(factor, anchor = { x: width / 2, y: height / 2 }) {
    check();
    if (finite(factor, "zoom factor") <= 0) throw new RangeError("Zoom factor must be positive");
    const { x, y } = point(anchor);
    engine.zoom(x, y, factor);
    schedule();
  }
  function panBy(dx, dy) {
    check();
    engine.pan(finite(dx, "dx"), finite(dy, "dy"));
    schedule();
  }
  function updatePosition(id, position) {
    check();
    const slot = ids.get(id);
    if (!slot) throw new Error("Unknown node: " + id);
    const next = point(position);
    engine.move_node(slot, next.x, next.y);
    data.nodes[slot - 1].position = next;
    schedule();
  }
  function moveNode(id, position) {
    updatePosition(id, position);
    options.onNodesChange?.(structuredClone(data.nodes));
  }
  function setGraph(graph, { fitView: fit = true } = {}) {
    check();
    const next = prepare(graph);
    try {
      engine.load(next.json);
    } catch (error) {
      throw failure(error);
    }
    cancelDrag();
    data = next.data;
    ids = next.ids;
    needsFit = fit;
    if (fit) fitView();
    else schedule();
  }
  function addNode(node) {
    setGraph({ nodes: [...data.nodes, node], edges: data.edges }, { fitView: false });
    options.onNodesChange?.(structuredClone(data.nodes));
  }
  function addEdge(edge) {
    setGraph({ nodes: data.nodes, edges: [...data.edges, edge] }, { fitView: false });
    options.onEdgesChange?.(structuredClone(data.edges));
  }
  function removeNode(id) {
    check();
    if (!ids.has(id)) return false;
    const nodes = data.nodes.filter((node) => node.id !== id);
    const edges = data.edges.filter((edge) => edge.source !== id && edge.target !== id);
    const changed = edges.length !== data.edges.length;
    setGraph({ nodes, edges }, { fitView: false });
    options.onNodesChange?.(structuredClone(data.nodes));
    if (changed) options.onEdgesChange?.(structuredClone(data.edges));
    return true;
  }
  function removeEdge(id) {
    check();
    if (!validId(id)) return false;
    const edges = data.edges.filter((edge) => edge.id !== id);
    if (edges.length === data.edges.length) return false;
    setGraph({ nodes: data.nodes, edges }, { fitView: false });
    options.onEdgesChange?.(structuredClone(data.edges));
    return true;
  }
  function local(event) {
    const box = canvas.getBoundingClientRect();
    return {
      x: ((event.clientX - box.left) * width) / box.width,
      y: ((event.clientY - box.top) * height) / box.height,
    };
  }
  function down(event) {
    if (pointer || event.button > 1) return;
    event.preventDefault();
    const { x, y } = local(event);
    const slot = event.button === 1 ? 0 : engine.select(x, y);
    const node = slot ? data.nodes[slot - 1] : null;
    if (event.isTrusted) canvas.setPointerCapture(event.pointerId);
    pointer = { id: event.pointerId, x, y, node, origin: node?.position, view: getViewport() };
    canvas.style.cursor = "grabbing";
    schedule();
    if (event.button === 0) options.onSelectionChange?.(node?.id ?? null);
  }
  function move(event) {
    if (!pointer || pointer.id !== event.pointerId) return;
    const { node, origin, view } = pointer;
    const pos = local(event);
    const dx = pos.x - pointer.x,
      dy = pos.y - pointer.y;
    if (node) updatePosition(node.id, { x: origin.x + dx / view.zoom, y: origin.y + dy / view.zoom });
    else engine.set_viewport(view.x + dx, view.y + dy, view.zoom);
    schedule();
  }
  function cancelDrag() {
    if (!pointer) return;
    const id = pointer.id;
    pointer = null;
    if (canvas.hasPointerCapture(id)) canvas.releasePointerCapture(id);
    canvas.style.cursor = "grab";
  }
  function up(event) {
    if (!pointer || pointer.id !== event.pointerId) return;
    if (event.type === "pointerup") move(event);
    const { node, origin } = pointer;
    cancelDrag();
    if (node && (node.position.x !== origin.x || node.position.y !== origin.y)) {
      options.onNodesChange?.(structuredClone(data.nodes));
      options.onNodeMove?.(node.id, { ...node.position });
    }
  }
  function wheel(event) {
    event.preventDefault();
    if (pointer) return;
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? height : 1;
    zoomBy(Math.exp(Math.max(-1, Math.min(1, -event.deltaY * unit * 0.002))), local(event));
  }
  function destroy() {
    if (destroyed) return;
    destroyed = true;
    cancelDrag();
    listeners.abort();
    observer.disconnect();
    cancelAnimationFrame(frame);
    canvas.remove();
    engine.free();
    mounted.delete(container);
  }
  const observer = new ResizeObserver(resize);
  if (interactive) {
    canvas.style.touchAction = "none";
    canvas.style.cursor = "grab";
    canvas.addEventListener("pointerdown", down, events);
    canvas.addEventListener("pointermove", move, events);
    for (const name of ["pointerup", "pointercancel", "lostpointercapture"])
      canvas.addEventListener(name, up, events);
    canvas.addEventListener("wheel", wheel, { ...events, passive: false });
  }
  resize();
  observer.observe(canvas);
  window.addEventListener("resize", resize, events);
  signal?.addEventListener("abort", destroy, { ...events, once: true });
  return {
    canvas,
    renderer,
    getViewport,
    fitView,
    panBy,
    zoomBy,
    moveNode,
    addNode,
    addEdge,
    removeNode,
    removeEdge,
    setGraph,
    destroy,
    getGraph() {
      check();
      return structuredClone(data);
    },
    setViewport(view) {
      check();
      const { x, y } = point(view);
      const zoom = finite(view.zoom, "zoom");
      if (zoom <= 0) throw new RangeError("Zoom must be positive");
      needsFit = false;
      engine.set_viewport(x, y, zoom);
      schedule();
    },
  };
}
