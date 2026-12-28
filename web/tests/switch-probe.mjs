const pause = () => new Promise(resolve => setTimeout(resolve, 850));
const round = ms => Math.round(ms * 100) / 100;

export async function measureSwitches(cdp, click, cycles) {
  const results = [];
  await pause();
  for (let i = 0; i < cycles * 2; i++) {
    // 复用面板的时间基准和长任务观察器，计时期间不导出整张图。
    await cdp.evaluate(`(async () => {
      const { Recording } = await import("/flow-recording.js");
      const gpu = document.querySelector("canvas").getContext("webgpu");
      window.switchRecording = new Recording(new wasmBindings.FlowSdk(), gpu ? "WebGPU" : "WebGL", {});
    })()`);
    await click();
    await pause();
    const data = await cdp.evaluate(`(() => {
      const recording = window.switchRecording;
      delete window.switchRecording;
      try { return recording.finish(false); } finally { recording.sdk.free(); }
    })()`);
    const stress = i % 2 === 0;
    const action = stress ? "stress" : "demo";
    const marks = [action, "documentReady", "templatesReady", "resetScene", "fitView"]
      .map(name => data.events.find(e => e.action === name)?.tMs);
    const [start, doc, templates, , fit] = marks;
    const frame = data.frames.find(f => f.tMs >= fit);
    if (data.droppedEvents || data.droppedFrames || !data.longTasks ||
        marks.some((t, j) => !Number.isFinite(t) || t < marks[j - 1]) ||
        frame?.totalNodes !== (stress ? 2560 : 6) || frame.totalEdges !== (stress ? 3768 : 6)) {
      throw new Error("场景切换、首帧规模或录制数据异常 " + JSON.stringify({ action, marks, frame }));
    }
    const end = frame.tMs + frame.paintMs;
    const tasks = data.longTasks.filter(t => t.tMs < end && t.tMs + t.durationMs > start);
    results.push({
      phase: i === 0 ? "first" : stress ? "repeat" : "exit",
      documentMs: round(doc - start), templatesMs: round(templates - doc),
      syncMs: round(frame.syncMs), toFitMs: round(fit - start),
      paintMs: round(frame.paintMs), toPaintEndMs: round(end - start),
      longTasks: tasks.map(t => ({ startMs: round(t.tMs - start), durationMs: t.durationMs })),
      otherLongTasks: data.longTasks.length - tasks.length,
      wasmBytes: data.summary.peakWasmBytes,
    });
  }
  return results;
}

export function summarizeSwitches(rows, median) {
  const summary = {};
  for (const phase of ["first", "repeat", "exit"]) {
    const samples = rows.filter(row => row.phase === phase);
    if (!samples.length) continue;
    const tasks = samples.flatMap(row => row.longTasks);
    const metrics = ["documentMs", "templatesMs", "syncMs", "toFitMs", "paintMs", "toPaintEndMs"];
    summary[phase] = {
      count: samples.length, longTasks: tasks.length,
      longestTaskMs: tasks.length ? Math.max(...tasks.map(t => t.durationMs)) : null,
      otherLongTasks: samples.reduce((n, row) => n + row.otherLongTasks, 0),
      median: Object.fromEntries(metrics.map(key => [key, round(median(samples.map(row => row[key])))])),
    };
  }
  return summary;
}
