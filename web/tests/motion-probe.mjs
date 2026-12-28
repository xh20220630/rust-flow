// 按 rAF 派发输入。帧率直接取录制帧的时间戳，独立于面板的滚动窗口。
export async function probeMotion() {
  const sdk = new wasmBindings.FlowSdk();
  const canvas = document.querySelector("canvas");
  const { nodes, viewport } = sdk.getGraph();
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
  const steps = 72;
  const node = nodes[1300];
  const x = (node.x + node.width / 2) * viewport.zoom + viewport.x;
  const y = (node.y + node.height / 2) * viewport.zoom + viewport.y + 64;
  const pointer = (type, clientX, clientY, shiftKey = false) => canvas.dispatchEvent(new PointerEvent(type, {
    bubbles: true, cancelable: true, pointerId: 1, pointerType: "mouse", isPrimary: true,
    button: type === "pointermove" ? -1 : 0, buttons: type === "pointerup" ? 0 : 1,
    clientX, clientY, shiftKey,
  }));
  const wheel = (deltaY, ctrlKey, deltaX = 0) => canvas.dispatchEvent(new WheelEvent("wheel", {
    clientX: (innerWidth - 304) / 2, clientY: (innerHeight + 64) / 2,
    deltaY, deltaX, ctrlKey, bubbles: true, cancelable: true,
  }));
  let zoom = viewport.zoom;
  const toZoom = level => {
    wheel(Math.log(level / zoom) / 0.003, true);
    zoom = level;
  };
  const pan = i => {
    const angle = (i - 0.5) * 2 * Math.PI / steps;
    wheel(3 * Math.sin(angle), false, 5 * Math.cos(angle));
  };
  const result = {};
  const round = n => Math.round(n * 100) / 100;
  async function measure(name, action, input, start) {
    await wait(320);
    await frame();
    if (start) {
      pointer("pointerdown", ...start);
      await frame();
      await frame();
    }
    sdk.startPerformanceRecording();
    for (let i = 1; i <= steps; i++) {
      await frame();
      input(i);
      if (i % 9 === 0) {
        const { fps, frameWindow: { intervalsMs } } = sdk.getPerformance();
        const total = intervalsMs.reduce((a, b) => a + b, 0);
        if (total && Math.abs(fps - 1000 * intervalsMs.length / total) > 0.001) {
          throw new Error("监测帧率与帧间隔不一致");
        }
      }
    }
    await frame();
    await frame();
    if (start) pointer("pointerup", ...start);
    await wait(180);
    const { frames, droppedFrames } = sdk.drainPerformanceRecording(true);
    const active = frames.filter(f => f.action === action);
    if (droppedFrames || active.length !== steps ||
        active.some(f => f.totalNodes !== 2560 || f.totalEdges !== 3768)) {
      throw new Error(name + " 交互帧数或场景规模异常，采到 " + active.length + " 帧");
    }
    const times = active.slice(1).map((f, i) => f.tMs - active[i].tMs).sort((a, b) => a - b);
    result[name] = {
      fps: round(1000 * times.length / (active.at(-1).tMs - active[0].tMs)),
      p50Ms: round(times[Math.floor(times.length * 0.5)]),
      p95Ms: round(times[Math.floor(times.length * 0.95)]),
      maxMs: round(times.at(-1)),
      overBudget: times.filter(ms => ms > 1000 / 60).length,
      peakPaintMs: round(Math.max(...active.map(f => f.paintMs))),
      p95SyncMs: round(active.map(f => f.syncMs).sort((a, b) => a - b)[Math.floor(steps * 0.95)]),
      textLines: active.reduce((n, f) => n + f.textLines, 0),
    };
  }
  try {
    await measure("drag", "dragNodes", i => pointer("pointermove",
      x + 96 * Math.sin(i * Math.PI / steps), y + 55 * Math.sin(i * Math.PI * 2 / steps)), [x, y]);
    await measure("pan", "pan", pan);
    await measure("zoomIn", "zoom", i => toZoom(viewport.zoom * (1.1 / viewport.zoom) ** (i / steps)));
    await measure("panDetail", "pan", pan);
    await measure("zoomDetail", "zoom", i => toZoom(1.1 + 0.085 * Math.sin(i * Math.PI * 4 / steps)));
    await measure("zoomOut", "zoom", i => toZoom(1.1 * (viewport.zoom / 1.1) ** (i / steps)));

    // 框选左上角 20 × 20 个节点，模拟每帧合并 8 个高频鼠标事件。
    sdk.clearSelection();
    sdk.fitView();
    await frame();
    const { x: left, y: top, zoom: scale } = sdk.getGraph().viewport;
    const bottom = top + 64 + (20 * 136 - 22) * scale;
    const right = left + (20 * 272 - 20) * scale;
    pointer("pointerdown", left - 8, top + 64 - 8, true);
    pointer("pointermove", right, bottom, true);
    pointer("pointerup", right, bottom, true);
    await frame();
    if (sdk.getGraph().selection.nodes.length !== 400) throw new Error("批量拖动框选范围错误");
    const sx = left + nodes[0].width / 2 * scale;
    const sy = top + 64 + nodes[0].height / 2 * scale;
    await measure("batchDrag", "dragNodes", i => {
      for (let j = 1; j <= 8; j++) {
        const angle = (i - 1 + j / 8) / steps * 2 * Math.PI;
        pointer("pointermove", sx + 40 * Math.sin(angle), sy + 22 * (1 - Math.cos(angle)));
      }
    }, [sx, sy]);
    const restored = sdk.getGraph().nodes;
    if (restored.some((n, i) => n.x !== nodes[i].x || n.y !== nodes[i].y)) {
      throw new Error("拖回原点后的节点坐标未恢复");
    }
    pointer("pointerdown", sx, sy);
    pointer("pointermove", sx + 20, sy);
    if (sdk.getNode(nodes[0].id).x <= nodes[0].x) throw new Error("帧内读取丢失位移");
    pointer("pointermove", sx, sy);
    pointer("pointerup", sx, sy);
    if (sdk.getNode(nodes[0].id).x !== nodes[0].x) throw new Error("松手时丢失末次位移");
    return result;
  } finally {
    sdk.free();
  }
}
