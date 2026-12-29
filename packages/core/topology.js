/** 固定宽度的数值列只跨一次 WASM 边界。槽位以 f32 精确编码，业务字符串无需逐帧序列化。 */
function records(values, stride, keys) {
  const rows = values instanceof Float32Array ? values : new Float32Array(values);
  if (rows.length % stride) throw new RangeError("记录长度错误");
  for (let i = 0; i < rows.length; i++) {
    const n = rows[i];
    if (!Number.isFinite(n) || (i % stride < keys && (!Number.isInteger(n) || n <= 0 || n >= 16777216))) {
      throw new RangeError("无效的场景编号或坐标");
    }
  }
  return rows;
}

/** 图更新和绘制分开提交，更新端点后调用 flushGraph 才读取端口或查询连线。 */
export function bindTopology(gpu, slots) {
  /** 保持缩放中心，传入和返回的位移均为屏幕像素。 */
  function camera(view, x, y, zoom, dx, dy) {
    const input = [view.x, view.y, view.zoom, x, y, zoom, dx, dy];
    if (!input.every(Number.isFinite) || zoom <= 0 || view.zoom <= 0) throw new RangeError("无效的相机");
    const [left, top] = gpu.camera(new Float64Array(input));
    return { x: left, y: top, zoom };
  }
  return {
    /** 替换交互模型，图集和可见实例由宿主按需复用。 */
    setGraph(nodes, edges = []) {
      const boxes = records(nodes, 5, 1), pairs = records(edges, 7, 3);
      gpu.reset_graph();
      gpu.graph_nodes(boxes);
      if (!gpu.graph_edges(pairs)) throw new RangeError("连接端点不存在或相同");
      return gpu.graph_flush();
    },
    updateNodes(rows) { gpu.graph_nodes(records(rows, 5, 1)); },
    /** 设备移动预览，列格式与 updateNodes 相同。每帧 flushGraph 只刷新关联端点。 */
    previewNodes(rows) { gpu.graph_preview_nodes(records(rows, 5, 1)); },
    /** 松手或撤回复位后调用。下一次 flushGraph 合并整次移动影响的连线。 */
    finishMoves() { gpu.graph_finish_moves(); },
    updateEdges(rows) {
      if (!gpu.graph_edges(records(rows, 7, 3))) throw new RangeError("连接端点不存在或相同");
    },
    removeGraph(nodes, edges) { gpu.graph_remove(Uint32Array.from(nodes), Uint32Array.from(edges)); },
    flushGraph() { return gpu.graph_flush(); },
    ports(id) { return gpu.graph_ports(id); },
    setParts(id, rows) { gpu.graph_parts(id, records(rows, 5, 1)); },
    /** 登记与最终 GPU 描边一致的命中折线和标签。移出视口时不传 key 即释放命中细节。 */
    setRoute(id, key, labels = []) {
      const value = slots.get(key);
      gpu.graph_route(id, value?.layer ?? 0, value?.id ?? 0, records(labels, 4, 0));
    },
    queryRect({ left, top, right, bottom }, ratio = 0, edges = false) {
      return gpu.graph_query(edges, records([left, top, right, bottom], 4, 0), ratio);
    },
    hitTest(x, y, radius = 5) {
      const [kind, id, part] = gpu.graph_hit(x, y, radius);
      return kind ? { kind: kind === 1 ? "node" : "edge", id, part } : null;
    },
    /** 返回两端都在指定设备集合内的连线编号，不修改选择状态。 */
    internalEdges(ids) { return gpu.graph_internal_edges(Uint32Array.from(ids)); },
    setSelection(ids) { return gpu.graph_selection(Uint32Array.from(ids)); },
    beginDrag(id, x, y) { return gpu.begin_drag(id, x, y); },
    dragTo(x, y, end = false) {
      const p = gpu.drag_to(x, y, end);
      return p.length ? { x: p[0], y: p[1] } : null;
    },
    panBy(view, dx, dy) { return camera(view, 0, 0, view.zoom, dx, dy); },
    zoomAt(view, x, y, zoom) { return camera(view, x, y, zoom, 0, 0); },
  };
}
