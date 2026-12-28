export function readZoomTrace(data) {
  const { width, height, devicePixelRatio } = data?.environment ?? {};
  const zoom = Array.isArray(data?.frames) ? data.frames.filter(f => f?.action === "zoom") : [];
  const wheels = Array.isArray(data?.events) ? data.events.filter(e => e?.action === "wheelZoom") : [];
  const initialZoom = data?.samples?.[0]?.zoom ?? data?.frames?.[0]?.zoom;
  const validLevel = level => Number.isFinite(level) && level >= 0.05 && level <= 3;
  const inputs = wheels.length
    ? wheels.map(e => [e.tMs, e.targetZoom])
    : zoom.map(f => [f.tMs, f.zoom]);
  if (data?.format !== "flow-studio.performance/v1" || !zoom.length || inputs.length > 4096 ||
      data.droppedFrames || data.droppedEvents || !validLevel(initialZoom) ||
      ![width, height, devicePixelRatio].every(v => Number.isFinite(v) && v > 0) ||
      !zoom.every(f => f.totalNodes === 2560 && f.totalEdges === 3768 && validLevel(f.zoom)) ||
      !inputs.every(([t, level], i) => validLevel(level) && Number.isFinite(t) &&
        t >= (inputs[i - 1]?.[0] ?? 0) && t <= 600000)) {
    throw new Error("请使用时间有序、数据完整且包含 1 到 4096 次缩放输入的压力图录制");
  }
  return {
    width: Math.round(width / devicePixelRatio), height: Math.round(height / devicePixelRatio),
    deviceScaleFactor: devicePixelRatio, initialZoom, inputs,
    source: wheels.length ? "wheelZoom" : "zoomFrames",
  };
}

// 旧录制只有渲染时间，用缩放帧估算输入节奏。两种格式均以画布中心为锚点。
export async function replayZoom({ initialZoom, inputs, source }) {
  const { Recording } = await import("/flow-recording.js");
  const sdk = new wasmBindings.FlowSdk();
  const canvas = document.querySelector("canvas");
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
  let previous = sdk.getPerformance().zoom;
  const clientX = (innerWidth - 304) / 2;
  const clientY = (innerHeight + 64) / 2;
  const targets = [];
  const zoomTo = level => {
    const delta = Math.log(level / previous);
    const steps = Math.max(1, Math.ceil(Math.abs(delta) / 0.35));
    const deltaY = delta / (steps * 0.003) || (level === 3 ? 100 : level === 0.05 ? -100 : 0);
    for (let i = 1; i <= steps && deltaY; i++) {
      canvas.dispatchEvent(new WheelEvent("wheel", {
        clientX, clientY, deltaY, ctrlKey: true, bubbles: true, cancelable: true,
      }));
      targets.push(previous * Math.exp(delta * i / steps));
    }
    previous = level;
  };
  zoomTo(initialZoom);
  await wait(600);
  targets.length = 0;
  const recording = new Recording(sdk, canvas.getContext("webgpu") ? "WebGPU" : "WebGL", {});
  const start = performance.now();
  for (const [time, level] of inputs) {
    const remaining = start + time - inputs[0][0] - performance.now();
    if (remaining > 0) await wait(remaining);
    zoomTo(level);
    if (performance.now() - recording.lastRead >= 1000) recording.tick(sdk.getPerformance());
  }
  await wait(400);
  await frame();
  const data = recording.finish(false);
  const finalZoom = sdk.getPerformance().zoom;
  sdk.free();
  const zoom = data.frames.filter(f => f.action === "zoom");
  const events = data.events.filter(e => e.action === "wheelZoom");
  if (data.droppedFrames || data.droppedEvents || !zoom.length ||
      Math.abs(finalZoom - inputs.at(-1)[1]) > 0.001 ||
      Math.abs(zoom.at(-1).zoom - finalZoom) > 0.001) {
    throw new Error(`缩放重放未完成，预期 ${inputs.at(-1)[1]}，实际 ${finalZoom}，共 ${zoom.length} 帧`);
  }
  if (events.length !== targets.length ||
      events.some((e, i) => Math.abs(e.targetZoom - targets[i]) > 0.001)) {
    throw new Error(`滚轮输入目标不一致，预期 ${targets.length} 次，实际 ${events.length} 次`);
  }
  // 单独核对每个有充足停顿的目标，防止只在末帧跳到正确比例。
  let index = 0;
  let settled = 0;
  for (const [i, event] of events.entries()) {
    const next = events[i + 1]?.tMs ?? data.durationMs;
    if (next - event.tMs < 180) continue;
    while (index < zoom.length && zoom[index].tMs < next) index++;
    const level = zoom[index - 1]?.zoom ?? initialZoom;
    if (Math.abs(level - event.targetZoom) > 0.001) {
      throw new Error(`第 ${i + 1} 次滚动停止后未到达目标比例 ${event.targetZoom}，实际 ${level}`);
    }
    settled++;
  }
  // 对照旧口径，保留相邻两次缩放之间 250 ms 内的停顿。
  const gaps = zoom.slice(1).map((f, i) => f.tMs - zoom[i].tMs)
    .filter(ms => ms <= data.maxInteractionGapMs).sort((a, b) => a - b);
  const jumps = zoom.map((f, i) => {
    const ratio = f.zoom / (zoom[i - 1]?.zoom ?? initialZoom);
    return 100 * (Math.max(ratio, 1 / ratio) - 1);
  }).sort((a, b) => a - b);
  const nodes = zoom.map(f => f.nodesMs).sort((a, b) => a - b);
  const last = zoom.at(-1);
  const refinements = data.frames.filter(f => f.action === "paint" && f.tMs > last.tMs);
  const detail = zoom.find(f => f.zoom >= 1);
  return {
    ...data.byAction.zoom, backend: data.environment.backend, build: data.environment.build,
    source, inputCount: inputs.length, settled, p95GapMs: gaps[Math.floor(gaps.length * 0.95)] ?? null,
    p95ZoomStepPercent: jumps[Math.floor(jumps.length * 0.95)], maxZoomStepPercent: jumps.at(-1),
    p95NodesMs: nodes[Math.floor(nodes.length * 0.95)], longTasks: data.summary.longTaskCount,
    firstDetailPaintMs: detail?.paintMs ?? null,
    refinementFrames: refinements.length,
    refinementPaintMs: refinements.reduce((sum, f) => sum + f.paintMs, 0),
    textLines: zoom.reduce((sum, f) => sum + f.textLines, 0),
    textEntries: data.samples.at(-1).cache.textEntries, wasmBytes: data.summary.peakWasmBytes,
  };
}
