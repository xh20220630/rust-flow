const FORMAT = "flow-studio.performance/v1";
const TARGET_MS = 1000 / 60;
const MAX_FRAMES = 60000;
const MAX_DURATION_MS = 10 * 60 * 1000;
const operations = ["pan", "dragNodes", "zoom", "marquee", "connect"];
const quantile = (sorted, q) => sorted[Math.floor(sorted.length * q)] ?? null;
const round = n => Math.round(n * 1000) / 1000;

export function summarize(frames) {
  const intervals = frames.map(f => f.intervalMs).filter(t => t > 0).sort((a, b) => a - b);
  const paint = frames.map(f => f.paintMs).sort((a, b) => a - b);
  const n = intervals.length;
  const elapsed = intervals.reduce((sum, t) => sum + t, 0);
  const overBudget = intervals.filter(t => t > TARGET_MS).length;
  return {
    frameCount: frames.length,
    intervalCount: n,
    activeMs: round(elapsed),
    fps: n ? round(1000 * n / elapsed) : null,
    p50Ms: quantile(intervals, 0.50),
    p95Ms: quantile(intervals, 0.95),
    p99Ms: quantile(intervals, 0.99),
    maxIntervalMs: intervals.at(-1) ?? null,
    overBudget,
    overBudgetPercent: n ? round(100 * overBudget / n) : null,
    p95PaintMs: quantile(paint, 0.95),
  };
}

function memorySample(snapshot, page, now) {
  const heap = performance.memory;
  return {
    wasmBytes: snapshot.wasmMemoryBytes,
    jsHeapUsedBytes: heap?.usedJSHeapSize ?? null,
    jsHeapTotalBytes: heap?.totalJSHeapSize ?? null,
    jsHeapLimitBytes: heap?.jsHeapSizeLimit ?? null,
    pageEstimateBytes: page.bytes ?? null,
    pageEstimateAgeMs: page.bytes == null ? null : Math.round(now - page.time),
  };
}

export class Recording {
  constructor(sdk, backend, page) {
    this.sdk = sdk;
    this.page = page;
    const wasm = performance.getEntriesByType("resource").find(e => e.name.endsWith(".wasm"));
    const surface = document.querySelector("canvas");
    this.data = {
      format: FORMAT,
      startedAt: new Date().toISOString(),
      environment: {
        build: wasm ? new URL(wasm.name).pathname.split("/").at(-1) : null,
        browser: navigator.userAgent.match(/(?:Edg|Chrome|Firefox|Version)\/[\d.]+/)?.[0] ?? null,
        backend, devicePixelRatio, width: surface.width, height: surface.height,
      },
      targetFps: 60,
      maxInteractionGapMs: 250,
      frames: [], events: [], samples: [], longTasks: [],
      droppedFrames: 0, droppedEvents: 0,
    };
    this.start = sdk.startPerformanceRecording();
    if (globalThis.PerformanceObserver?.supportedEntryTypes?.includes("longtask")) {
      this.observer = new PerformanceObserver(list => this.addTasks(list.getEntries()));
      this.observer.observe({ type: "longtask" });
    } else {
      this.data.longTasks = null;
    }
    this.sample(sdk.getPerformance());
  }

  addTasks(entries) {
    for (const { startTime, duration } of entries) {
      if (startTime >= this.start) {
        this.data.longTasks.push({ tMs: round(startTime - this.start), durationMs: duration });
      }
    }
  }

  get elapsed() {
    return performance.now() - this.start;
  }

  mark(action) {
    this.data.events.push({ action, tMs: round(this.elapsed) });
  }

  sample(snapshot) {
    const now = performance.now();
    this.lastRead = now;
    this.data.samples.push({
      tMs: round(now - this.start),
      memory: memorySample(snapshot, this.page, now),
      zoom: snapshot.zoom, detailLevel: snapshot.detailLevel, cache: snapshot.cache,
      sceneSync: snapshot.sceneSync, drawn: snapshot.drawn,
    });
  }

  drain(stop) {
    const batch = this.sdk.drainPerformanceRecording(stop);
    this.data.frames.push(...batch.frames);
    this.data.events.push(...batch.events);
    this.data.droppedFrames += batch.droppedFrames;
    this.data.droppedEvents += batch.droppedEvents;
  }

  tick(snapshot) {
    if (performance.now() - this.lastRead >= 1000) {
      this.sample(snapshot);
      this.drain(false);
    }
    return this.elapsed >= MAX_DURATION_MS || this.data.frames.length >= MAX_FRAMES;
  }

  finish(automatic) {
    const data = this.data;
    data.durationMs = round(this.elapsed);
    data.stopReason = automatic ? "limit" : "manual";
    this.drain(true);
    if (this.observer) {
      this.addTasks(this.observer.takeRecords());
      this.observer.disconnect();
    }
    this.sample(this.sdk.getPerformance());
    data.samples.at(-1).tMs = data.durationMs;
    data.events.sort((a, b) => a.tMs - b.tMs);
    data.summary = summarize(data.frames);
    const used = data.samples.map(s => s.memory.jsHeapUsedBytes).filter(Number.isFinite);
    data.summary.peakJsHeapBytes = used.length ? Math.max(...used) : null;
    data.summary.peakWasmBytes = Math.max(...data.samples.map(s => s.memory.wasmBytes));
    data.summary.longTaskCount = data.longTasks?.length ?? null;
    data.byAction = {};
    for (const action of operations) {
      const frames = data.frames.filter(f => f.action === action);
      if (frames.length) data.byAction[action] = summarize(frames);
    }
    return data;
  }
}

export function downloadRecording(data) {
  const blob = new Blob([JSON.stringify(data)], { type: "application/json" });
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = `flow-perf-${data.startedAt.replace(/[:.]/g, "-")}.json`;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
}

// 只读取录制格式中的数值。重新计算基准统计，避免信任文件内已有的汇总值。
export async function readBaseline(file) {
  if (file.size > 64 * 1024 * 1024) throw new Error("请使用 64 MiB 以内的录制文件");
  const data = JSON.parse(await file.text());
  if (data?.format !== FORMAT || !Array.isArray(data.frames) || !data.samples?.[0]?.sceneSync || !data.environment ||
      !data.frames.every(f => Number.isFinite(f?.paintMs) && f.paintMs >= 0 &&
        (f.intervalMs === null || (Number.isFinite(f.intervalMs) && f.intervalMs > 0 && f.intervalMs <= 250)))) {
    throw new Error("请选择 Flow Studio 导出的性能 JSON");
  }
  const summary = summarize(data.frames);
  if (!summary.intervalCount) throw new Error("该录制没有连续交互帧，请换一个文件");
  return { summary, workload: workload(data) };
}

export function workload(data) {
  const env = data.environment;
  const scene = data.samples[0].sceneSync;
  let minNodes = scene.nodesTotal, maxNodes = minNodes, minEdges = scene.edgesTotal, maxEdges = minEdges;
  for (const f of data.frames) {
    minNodes = Math.min(minNodes, f.totalNodes);
    maxNodes = Math.max(maxNodes, f.totalNodes);
    minEdges = Math.min(minEdges, f.totalEdges);
    maxEdges = Math.max(maxEdges, f.totalEdges);
  }
  return JSON.stringify([env.backend, env.width, env.height, env.devicePixelRatio,
    scene.nodesTotal, scene.edgesTotal, minNodes, maxNodes, minEdges, maxEdges, data.samples[0].zoom,
    operations.filter(action => data.frames.some(f => f.action === action))]);
}
