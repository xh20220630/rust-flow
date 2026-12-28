// 下一次 rAF 立即切换输入，缩放尚未结束就按下指针。
export async function probeTransitions(reverse = false, detail = false) {
  const cycles = 12;
  const { Recording } = await import("/flow-recording.js");
  const sdk = new wasmBindings.FlowSdk();
  const canvas = document.querySelector("canvas");
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const gpu = globalThis.GPUQueue?.prototype;
  const original = gpu?.writeBuffer;
  const writeTexture = gpu?.writeTexture;
  let recording;
  try {
    const { nodes, edges, viewport } = sdk.getGraph();
    if (nodes.length !== 2560 || edges.length !== 3768 || devicePixelRatio !== 1 || !canvas.getContext("webgpu")) {
      throw Error("连续切换测试需要 DPR 1 的 WebGPU 压力图");
    }
    const node = nodes[1312];
    const center = v => [
      v.x + (node.x + node.width / 2) * v.zoom,
      v.y + (node.y + node.height / 2) * v.zoom + 64,
    ];
    let [x, y] = center(viewport).map(Math.round);
    const pointer = (type, pan, dx = 0, dy = 0) => canvas.dispatchEvent(new PointerEvent(type, {
      pointerId: 1, isPrimary: true, pointerType: "mouse", bubbles: true, cancelable: true,
      button: type === "pointermove" ? -1 : pan ? 1 : 0, buttons: type === "pointerup" ? 0 : pan ? 4 : 1,
      clientX: x + dx, clientY: y + dy,
    }));
    const wheel = (dy, ctrlKey, dx = 0) => canvas.dispatchEvent(new WheelEvent("wheel", {
      bubbles: true, cancelable: true, ctrlKey, clientX: x, clientY: y, deltaX: dx, deltaY: dy,
    }));
    if (detail) {
      const delta = Math.log(1.1 / viewport.zoom) / (8 * 0.003);
      for (let i = 0; i < 8; i++) wheel(delta, true);
      await new Promise(resolve => setTimeout(resolve, 700));
    }
    const initial = detail ? sdk.getGraph().viewport : viewport;
    const [x0, y0] = center(initial);
    x = Math.round(x0);
    y = Math.round(y0);
    sdk.selectNode(node.id);
    await frame();
    await frame();
    const quads = [], inputs = [], atlasWrites = [];
    recording = new Recording(sdk, "WebGPU", {});
    gpu.writeTexture = function(destination) {
      if (destination.texture.label === "atlas") atlasWrites.push(recording.elapsed);
      return writeTexture.apply(this, arguments);
    };
    // GPUI 0.3 的首批实例为 40 个 32 位字段的 Quad。直接检查上传的选中框，避免逐帧导出整张图。
    gpu.writeBuffer = function(buffer, offset, source, start = 0, length) {
      const result = original.apply(this, arguments);
      if (buffer.label !== "instance_buffer" || offset !== 0) return result;
      const unit = source.BYTES_PER_ELEMENT || 1;
      const bytes = length == null ? source.byteLength - start * unit : length * unit;
      const data = new Float32Array(source.buffer || source, (source.byteOffset || 0) + start * unit, bytes / 4);
      const time = recording.elapsed;
      for (let i = 0; i + 40 <= data.length; i += 40) {
        // 选中光晕在节点四周各扩展 5 px，透明度 0.16。裁剪可将同一框拆成多个实例。
        if (Math.abs(data[i + 15] - 0.16) > 0.0001) continue;
        const w = data[i + 4], h = data[i + 5];
        if (w <= 10 || Math.abs((w - 10) * node.height / node.width - (h - 10)) > 2) continue;
        quads.push({ tMs: time, x: data[i + 2] + w / 2, y: data[i + 3] + h / 2, w });
        break;
      }
      return result;
    };
    let held = null, startMs = 0;
    let direction = 1;
    const order = reverse ? ["pan", "dragNodes", "zoom"] : ["dragNodes", "pan", "zoom"];
    for (let cycle = 0; cycle < cycles; cycle++) {
      for (const action of order) {
        const pan = action === "pan";
        const scroll = pan && cycle % 2 === 1;
        const zoom = action === "zoom";
        const count = zoom ? 9 : 16;
        for (let step = 1; step <= count; step++) {
          await frame();
          if (held !== null && step === 1) {
            pointer("pointerup", held);
            held = null;
          }
          const offset = zoom ? 0 : Math.min(step, count - step);
          const dx = offset * (pan ? -4 : 3), dy = offset * (pan ? 3 : 2);
          if (zoom) {
            if (step === 1) {
              const scale = sdk.getPerformance().zoom;
              if (detail) direction = scale >= 1.36 ? -1 : 1;
              else if (scale >= 1.05) direction = -1;
              else if (scale <= 0.15) direction = 1;
            }
            if ((step - 1) % 3 !== 0) continue;
          }
          const tMs = recording.elapsed;
          if (step === 1) startMs = tMs;
          inputs.push({ action, startMs, tMs, dx, dy, cycle });
          if (zoom) {
            wheel(direction * 100, true);
          } else if (scroll) {
            const sign = step <= count / 2 ? 1 : -1;
            wheel(3 * sign, false, -4 * sign);
          } else {
            if (step === 1) {
              pointer("pointerdown", pan);
              held = pan;
            }
            pointer("pointermove", pan, dx, dy);
          }
        }
      }
    }
    await new Promise(resolve => setTimeout(resolve, 300));
    gpu.writeBuffer = original;
    gpu.writeTexture = writeTexture;
    const data = recording.finish(false);
    recording = null;
    const end = sdk.getNode(node.id);
    if (data.droppedFrames || data.droppedEvents || !end ||
        Math.hypot(end.x - node.x, end.y - node.y) * data.frames.at(-1).zoom > 1) {
      throw Error("连续切换丢样或拖回原点后节点发生偏移");
    }
    const rows = [], repaints = [];
    let q = 0, k = 0, write = 0;
    for (const [i, f] of data.frames.entries()) {
      while (atlasWrites[write] < f.tMs) write++;
      const start = write;
      const next = data.frames[i + 1]?.tMs ?? Infinity;
      while (write < atlasWrites.length && atlasWrites[write] < next) write++;
      const atlas = write - start;
      if (f.action === "paint") {
        repaints.push({ t: f.tMs, paint: f.paintMs, atlas, textLines: f.textLines, preview: f.previewLabels });
        continue;
      }
      while (q < quads.length && quads[q].tMs < f.tMs) q++;
      const rect = quads[q++];
      if (!rect || rect.tMs >= next ||
          Math.abs(rect.w - 10 - node.width * f.zoom) > 1.1) {
        throw Error("第 " + i + " 帧无法核对 WebGPU 选中框，检查实例布局和节点可见性");
      }
      while (k + 1 < inputs.length && inputs[k + 1].tMs <= f.tMs) k++;
      const input = inputs[k];
      if (input.tMs > f.tMs || input.action !== f.action) throw Error("输入与画面不符 " + input.action + " / " + f.action);
      const prev = rows.at(-1);
      const scale = f.zoom / initial.zoom;
      // 鼠标取整后会偏离节点中心，缩放时这段偏移也会等比变化。
      const expectedX = x + (x0 - x) * scale + input.dx;
      const expectedY = y + (y0 - y) * scale + input.dy;
      const error = Math.hypot(rect.x - expectedX, rect.y - expectedY);
      rows.push({
        action: f.action, cycle: input.cycle, t: f.tMs, zoom: f.zoom, x: rect.x, y: rect.y,
        ms: prev ? f.tMs - prev.t : null, upload: rect.tMs, uploadGap: prev ? rect.tMs - prev.upload : null,
        inputMs: f.tMs - input.startMs, paint: f.paintMs, atlas, textLines: f.textLines, preview: f.previewLabels,
        shift: prev ? Math.hypot(rect.x - prev.x, rect.y - prev.y) : 0, error,
        change: prev ? 100 * (Math.max(f.zoom / prev.zoom, prev.zoom / f.zoom) - 1) : 0,
        transition: prev && prev.action !== f.action ? prev.action + ">" + f.action : null,
      });
    }
    const switches = rows.filter(r => r.transition);
    if (switches.length !== cycles * order.length - 1) throw Error("缺少交互段，实际切换 " + switches.length + " 次");
    if (data.frames.at(-1).previewLabels) throw Error("停止输入后精细文字尚未恢复");
    if (repaints.some(f => f.t > rows.at(-1).t && f.textLines !== rows.at(-1).textLines)) {
      throw Error("停止输入后补绘改变了文字行数");
    }
    return { rows, repaints, build: data.environment.build, longTasks: data.summary.longTaskCount, reverse, detail };
  } finally {
    if (gpu && original) gpu.writeBuffer = original;
    if (gpu && writeTexture) gpu.writeTexture = writeTexture;
    if (recording) recording.finish(false);
    sdk.free();
  }
}

export function summarizeTransitions(runs) {
  const rows = runs.flatMap(r => r.rows.filter(f => f.ms != null));
  const transitions = rows.filter(f => f.transition);
  const round = n => Math.round(n * 1000) / 1000;
  const stats = a => {
    const percentile = (key, q) => round(a.map(r => r[key]).sort((a, b) => a - b)[Math.floor(a.length * q)]);
    const max = key => round(Math.max(...a.map(r => r[key])));
    return {
      count: a.length, p50Ms: percentile("ms", 0.5), p95Ms: percentile("ms", 0.95), maxMs: max("ms"),
      p95UploadGapMs: percentile("uploadGap", 0.95), maxUploadGapMs: max("uploadGap"),
      over120Upload: a.filter(r => r.uploadGap > 1000 / 120).length,
      medianPaintMs: percentile("paint", 0.5), p95PaintMs: percentile("paint", 0.95),
      maxAtlasWrites: max("atlas"), atlasWrites: a.reduce((n, r) => n + r.atlas, 0),
      over120: a.filter(r => r.ms > 1000 / 120).length, over60: a.filter(r => r.ms > 1000 / 60).length,
      maxShiftPx: max("shift"), maxErrorPx: max("error"), maxZoomPercent: max("change"),
    };
  };
  const byType = {};
  for (const key of new Set(transitions.map(r => r.transition))) {
    byType[key] = stats(transitions.filter(r => r.transition === key));
  }
  const entries = runs.flatMap(r => r.rows.filter((f, i, a) =>
    f.transition || a[i - 1]?.transition || a[i - 2]?.transition));
  const zoomExit = transitions.filter(r => r.transition.startsWith("zoom>"));
  const afterZoom = runs.flatMap(r => r.rows.filter((f, i, a) =>
    a[i - 1]?.transition?.startsWith("zoom>") || a[i - 2]?.transition?.startsWith("zoom>")));
  const repaints = runs.flatMap(r => r.repaints);
  return {
    runs: runs.length, build: runs[0].build, all: stats(rows),
    fps: round(rows.length * 1000 / rows.reduce((sum, r) => sum + r.ms, 0)),
    minZoom: round(Math.min(...rows.map(r => r.zoom))), maxZoom: round(Math.max(...rows.map(r => r.zoom))),
    longTasks: runs.some(r => r.longTasks == null) ? null : runs.reduce((n, r) => n + r.longTasks, 0),
    switches: stats(transitions), firstThree: stats(entries), byType,
    zoomExit: stats(zoomExit), afterZoom: stats(afterZoom),
    repaints: { count: repaints.length, maxAtlasWrites: Math.max(0, ...repaints.map(r => r.atlas)),
      maxPaintMs: round(Math.max(0, ...repaints.map(r => r.paint))) },
    maxFirstInputMs: round(Math.max(...transitions.map(r => r.inputMs))),
  };
}
