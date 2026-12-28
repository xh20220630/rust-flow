// 每帧派发一次位移，便于在内嵌预览和独立浏览器中使用相同的输入节奏。
export async function probeDrag(steps = 72) {
  const sdk = new wasmBindings.FlowSdk();
  const canvas = document.querySelector("canvas");
  const webgpu = !!canvas.getContext("webgpu");
  const gl = webgpu ? null : canvas.getContext("webgl2");
  const { viewport: vp, nodes } = sdk.getGraph();
  if (nodes.length !== 2560 || vp.zoom >= 0.08) {
    sdk.free();
    throw new Error("请先切换到全景压力图");
  }
  const n = nodes[0];
  const x = (n.x + n.width / 2) * vp.zoom + vp.x;
  const y = (n.y + n.height / 2) * vp.zoom + vp.y + 64;
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const stats = [], restore = [], pending = [];
  const emit = (type, i) => canvas.dispatchEvent(new PointerEvent(type, {
    bubbles: true, cancelable: true, pointerId: 1, pointerType: "mouse", isPrimary: true,
    button: type === "pointermove" ? -1 : 0, buttons: type === "pointerup" ? 0 : 1,
    clientX: x + 120 * i / steps, clientY: y + 64 * i / steps,
  }));
  let row;
  function wrap(proto, key, fn) {
    const method = proto[key];
    proto[key] = function(...args) {
      const result = method.apply(this, args);
      if (row) fn(this, row, args);
      return result;
    };
    restore.push(() => { proto[key] = method; });
  }
  const upload = (r, source, offset, count) => {
    const unit = source?.BYTES_PER_ELEMENT || 1;
    const bytes = count == null ? source.byteLength - (offset || 0) * unit : count * unit;
    if (r.firstWrite == null) {
      r.firstWrite = performance.now() - r.start;
    }
    r.bytes += bytes;
    r.largest = Math.max(bytes, r.largest);
    r.buffers++;
  };
  // 原型钩子只在独立诊断期间生效，队列完成时间含事件循环等待。
  try {
    const raf = window.requestAnimationFrame;
    window.requestAnimationFrame = function(callback) {
      return raf.call(this, time => {
        const start = performance.now();
        const r = row;
        callback(time);
        if (r) r.callback = Math.max(r.callback || 0, performance.now() - start);
      });
    };
    restore.push(() => {window.requestAnimationFrame = raf;});
    if (webgpu) {
      wrap(GPUQueue.prototype, "writeBuffer", (_, r, a) => {
        const before = r.bytes;
        upload(r, a[2], a[3], a[4]);
        if (a[0].label === "instance_buffer" && a[1] === 0) r.quadBytes = r.bytes - before;
      });
      wrap(GPUQueue.prototype, "writeTexture", (_, r, a) => {r.texture += a[1].byteLength;});
      wrap(GPURenderPassEncoder.prototype, "draw", (_, r, a) => {r.draws++;r.instances += a[1] ?? 1;});
      wrap(GPUQueue.prototype, "submit", (q, r) => {
        const t = performance.now();
        r.submit = t - r.start;
        if (r.i % 4 === 0) pending.push(q.onSubmittedWorkDone().then(() => {r.queue = performance.now() - t;}));
      });
    } else if (gl) {
      wrap(WebGL2RenderingContext.prototype, "bufferSubData", (_, r, a) => upload(r, a[2], a[3], a[4] || undefined));
      wrap(WebGL2RenderingContext.prototype, "drawArraysInstanced", (_, r, a) => {r.draws++;r.instances += a[3];});
    }
    const idle = [];
    for (let i = 0; i < 12; i++) idle.push(await frame());
    const press = performance.now();
    emit("pointerdown", 0);
    await frame();
    const pressMs = performance.now() - press;
    const pressNodesMs = sdk.getPerformance().paintBreakdown.nodesMs;
    await frame();
    for (let i = 1; i <= steps; i++) {
      row = { i, start: performance.now(), bytes: 0, largest: 0, texture: 0, buffers: 0, draws: 0, instances: 0 };
      emit("pointermove", i);
      row.event = performance.now() - row.start;
      await frame();
      row.elapsed = performance.now() - row.start;
      const s = sdk.getPerformance();
      Object.assign(row, {
        paint: s.paintMs, edges: s.paintBreakdown.edgesMs, nodes: s.paintBreakdown.nodesMs,
        reused: s.drawn.reusedEdges, batches: s.drawn.nodeBatches, reusedNodes: s.drawn.reusedNodes,
      });
      stats.push(row);
    }
    row = null;
    emit("pointerup", steps);
    await frame(); await frame();
    await Promise.all(pending);
    const median = values => values.length ? +values.sort((a,b) => a-b)[Math.floor(values.length / 2)].toFixed(3) : null;
    // 当前 GPUI WebGPU 后端先写入矩形实例，再写入路径和文字。
    const fields = [
      "elapsed", "event", "callback", "firstWrite", "paint", "edges", "nodes",
      "bytes", "quadBytes", "texture", "largest", "buffers", "draws", "instances",
      "submit", "queue", "reused", "batches", "reusedNodes",
    ];
    const p = sdk.getPerformance(), end = sdk.getNode(n.id);
    if (Math.abs((end.x - n.x)*vp.zoom - 120) > 1 || p.nodeDrag.intervalCount < steps / 2) throw new Error("画布拖动未完整执行");
    return { webgpu, pressMs, pressNodesMs, idle: median(idle.slice(1).map((t,i) => t - idle[i])), ...p.nodeDrag,
      ...Object.fromEntries(fields.map(k => [k, median(stats.map(r => r[k]).filter(Number.isFinite))])) };
  } finally {
    for (const undo of restore) undo();
    sdk.free();
  }
}
