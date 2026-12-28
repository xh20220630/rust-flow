import { Recording, downloadRecording, readBaseline, workload } from "./flow-recording.js";

const panel = document.getElementById("flow-performance");
const budget = 1000 / 60;
const mib = bytes => (bytes / 1048576).toFixed(1);
const ms = value => `${value.toFixed(2)} ms`;
const icons = {
  record: '<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="4" fill="currentColor" stroke="none"/>',
  stop: '<rect x="5" y="5" width="14" height="14" rx="2.5" fill="currentColor" stroke="none"/>',
  download: '<path d="M12 3v12m-5-5 5 5 5-5M4 15v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4"/>',
  activity: '<path d="M2 12h5l3-9 4 18 3-9h5"/>',
  memory: '<rect x="5" y="5" width="14" height="14" rx="3"/><path d="M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3M9 9h6v6H9z"/>',
  layers: '<path d="m12 3 10 5-10 5L2 8zM2 12l10 5 10-5M2 16l10 5 10-5"/>',
  refresh: '<path d="M20 6v5h-5M4 18v-5h5M20 11a8 8 0 0 0-14-5M4 13a8 8 0 0 0 14 5"/>',
  caret: '<path d="m9 6 6 6-6 6"/>',
  compare: '<path d="M4 7h16l-4-4M20 17H4l4 4"/>',
  scene: '<rect x="3" y="3" width="7" height="7" rx="2"/><rect x="14" y="14" width="7" height="7" rx="2"/><path d="M10 6h5a3 3 0 0 1 3 3v5M6 10v5a3 3 0 0 0 3 3h5"/>',
  pointer: '<path d="m5 3 15 10-7 1-4 7z"/>',
  thread: '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l4 2"/>',
};
const icon = name => `<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor"
  stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${icons[name]}</svg>`;
const field = key => `<span data-field="${key}">—</span>`;
const row = (label, key) => `<div class="line"><span>${label}</span>${field(key)}</div>`;
const group = (name, title, value, body) => `<details class="group"><summary>${icon(name)}${title}${field(value)}${icon("caret")}</summary><div class="body">${body}</div></details>`;
const metric = (label, key, unit) => `<div class="metric"><div>${label}</div><strong>${field(key)}</strong><small>${unit}</small></div>`;
const part = (label, key) => `<div class="part"><span>${label}</span><div class="track"><i></i></div>${field(key)}</div>`;

panel.innerHTML = `
  <div class="tools">
    <button type="button" id="perf-record" disabled>${icon("record")}开始录制</button>
    <button type="button" id="perf-export" disabled title="停止录制后可下载">${icon("download")}导出 JSON</button>
  </div>
  <div id="perf-status" role="status" hidden></div>
  <details class="report" hidden>
    <summary>${icon("thread")}本次录制${field("duration")}${icon("caret")}</summary>
    <div class="body">
      <div class="report-values"><div>平均 FPS<b data-field="avg"></b></div><div>P95 间隔<b data-field="recordP95"></b></div><div>超预算<b data-field="ratio"></b></div></div>
      <div class="timeline">
        <div class="axis"><span>帧间隔峰值</span>${field("peak")}</div>
        <svg viewBox="0 0 240 46" preserveAspectRatio="none" tabindex="0" role="group" aria-label="录制时间轴，使用左右方向键查看各时段最慢帧">
          <path fill="var(--accent)"/><path fill="var(--orange)"/>
          <path stroke="#30334a" stroke-width="1.5"/>
        </svg>
        <div class="axis"><span>00:00</span>${field("endTime")}</div>
      </div>
      <p data-field="note"></p>
      <button id="perf-compare" type="button">${icon("compare")}对比历史 JSON</button>
      <input type="file" id="perf-file" accept=".json,application/json" hidden>
      <div class="comparison" hidden aria-live="polite">
        <div>指标</div><div>历史</div><div>本次</div><div>变化</div>
        <div>FPS</div>${field("oldFps")}${field("newFps")}${field("diffFps")}
        <div>P95</div>${field("oldP95")}${field("newP95")}${field("diffP95")}
      </div>
      <p data-field="compareNote" hidden></p>
      <footer>刷新页面或再次录制前，请先导出。</footer>
    </div>
  </details>
  <section class="frames">
    <h2>${icon("activity")}交互表现<span class="state" data-field="state"></span></h2>
    <div class="frame-card">
      <div class="pair">
        ${metric("平均交互帧率", "fps", "FPS")}
        <div title="95% 的采样间隔不超过此值，越低越好">${metric("P95 帧间隔", "p95", "ms")}</div>
      </div>
      <div class="plot" tabindex="0" role="group" aria-label="交互帧间隔，左右方向键查看每帧耗时">
        <svg viewBox="0 0 240 70" preserveAspectRatio="none" aria-hidden="true">
          <path id="frame-fast" fill="var(--accent)"/><path id="frame-slow" fill="var(--orange)"/>
          <path id="frame-budget" stroke="#969eb6" stroke-dasharray="3 3"/>
        </svg>
        <div class="empty">拖动或缩放画布，查看帧间隔</div>
        <span class="cursor" hidden></span><output hidden></output>
      </div>
      <div class="axis">${field("samples")}<span>目标 16.7 ms</span></div>
    </div>
    <div class="line slow"><span>超预算帧</span>${field("slow")}</div>
    ${row("平均 / 最长间隔", "interval")}
  </section>
  <section class="memory">
    <h2>${icon("memory")}浏览器内存<span class="measure">${field("pageAge")}<button type="button" title="重新测量页面内存" aria-label="重测页面内存" hidden>${icon("refresh")}</button></span></h2>
    <div class="pair">
      <div>${metric("JS 堆已用", "used", "MiB")}<svg class="trend" viewBox="0 0 110 26" preserveAspectRatio="none" aria-label="最近一分钟 JS 堆变化"><path/><path/></svg></div>
      <div>${metric("WASM 容量", "wasm", "MiB")}<svg class="trend" viewBox="0 0 110 26" preserveAspectRatio="none" aria-label="最近一分钟 WASM 容量变化"><path/><path/></svg></div>
    </div>
    ${row("页面内存估算", "page")}
    <details class="more"><summary>内存明细${icon("caret")}</summary>
      ${row("JS 堆已分配 / 上限", "heap")}
      <p>曲线显示最近一分钟的采样。页面估算可能只覆盖部分内存，WASM 显示线性内存容量，各项不能相加。</p>
    </details>
  </section>
  <section class="paint">
    <h2>${icon("layers")}画布绘制<span class="backend" data-field="backend"></span></h2>
    <div class="paint-total">${field("paintLabel")}${field("paint")}</div>
    ${part("节点", "nodes")}${part("连线", "edges")}${part("网格", "grid")}
    <details class="more"><summary>绘制明细${icon("caret")}</summary>
      ${row("最近一帧 CPU 绘制", "latest")}${row("平滑绘制 / 预算占用", "budget")}
      ${row("连线路径构造", "build")}${row("GPUI 连线分块与提交", "submit")}
      <p>横条表示各部分在绘制耗时中的占比。CPU 计时不含 GPU 执行时间。</p>
    </details>
  </section>
  <div class="groups">
    ${group("scene", "场景与缓存", "reuse",
      row("场景同步 / 平滑", "sync") + row("重建 / 移除", "rebuilt") + row("复用节点 / 连线", "sceneReuse") +
      row("文字 / 布局缓存", "cache") + row("已登记图片", "images"))}
    ${group("layers", "绘制输出", "zoom",
      row("绘制节点 / 总数", "drawNodes") + row("绘制连线 / 总数", "drawEdges") + row("文本行 / 路径对象", "output") +
      row("节点纹理批次", "batches") + row("复用节点 / 连线", "drawReuse") + row("画布像素", "pixels") + row("细节级别", "level"))}
    ${group("pointer", "节点拖动", "dragCount",
      row("移动帧率", "dragFps") + row("P95 帧间隔", "dragP95") + row("末帧纹理批次", "dragBatches") +
      row("末帧复用节点 / 连线", "dragReuse") + "<p>仅统计最近一次节点拖动，保留最多 120 个移动帧间隔。</p>")}
    ${group("thread", "浏览器主线程", "tasks", row("最长任务", "longest") + "<p>统计本页加载以来超过或等于 50 ms 的任务，包含初始化。</p>")}
  </div>`;

const $ = selector => panel.querySelector(selector);
const fields = Object.fromEntries([...panel.querySelectorAll("[data-field]")].map(el => [el.dataset.field, el]));
const bars = panel.querySelectorAll(".track i");
const remeasure = $(".measure button");
const page = {};
const canMeasure = globalThis.crossOriginIsolated && typeof performance.measureUserAgentSpecificMemory === "function";
const trends = panel.querySelectorAll(".trend");
const memory = [];
let nextMeasure = 0, nextHeap = 0, measuring = false;
let sdk, timer, recording, lastRecording, backend;

function show(key, value) {
  if (fields[key].textContent !== value) fields[key].textContent = value;
}

async function measurePage() {
  if (measuring || !canMeasure) return;
  measuring = true;
  remeasure.disabled = true;
  show("pageAge", "测量中");
  try {
    const result = await performance.measureUserAgentSpecificMemory();
    if (Number.isFinite(result.bytes)) {
      page.bytes = result.bytes;
      page.time = performance.now();
    }
  } catch {
    page.bytes = undefined;
  } finally {
    measuring = false;
    remeasure.disabled = false;
    nextHeap = 0;
    nextMeasure = performance.now() + 60000;
  }
}
remeasure.hidden = !canMeasure;
remeasure.addEventListener("click", measurePage);

function drawTrend(svg, key, now) {
  const points = memory.filter(s => Number.isFinite(s[key]));
  const values = points.map(p => p[key]);
  const max = Math.max(1, ...values);
  const min = Math.max(0, Math.min(...values, max * 0.85) - max * 0.05);
  const span = Math.max(5000, now - memory[0].t);
  const x = t => (110 - 110 * (now - t) / span).toFixed(2);
  const line = points.map((p, i) => `${i ? "L" : "M"}${x(p.t)} ${(23 - 19 * (p[key] - min) / (max - min)).toFixed(2)}`).join("");
  svg.children[0].setAttribute("d", line ? `${line}V26H${x(points[0].t)}Z` : "");
  svg.children[1].setAttribute("d", line);
}

function renderMemory(bytes, now) {
  show("wasm", mib(bytes));
  if (now < nextHeap) return;
  nextHeap = now + 1000;
  const heap = performance.memory;
  const hasHeap = Number.isFinite(heap?.usedJSHeapSize);
  fields.used.closest(".metric").querySelector("small").hidden = !hasHeap;
  show("used", hasHeap ? mib(heap.usedJSHeapSize) : "不可用");
  show("heap", Number.isFinite(heap?.totalJSHeapSize) && Number.isFinite(heap.jsHeapSizeLimit)
    ? `${mib(heap.totalJSHeapSize)} / ${mib(heap.jsHeapSizeLimit)} MiB` : "浏览器未提供");
  if (memory.length && now - memory.at(-1).t > 3000) memory.length = 0;
  memory.push({ t: now, js: heap?.usedJSHeapSize, wasm: bytes });
  while (memory[0].t < now - 60000) memory.shift();
  drawTrend(trends[0], "js", now);
  drawTrend(trends[1], "wasm", now);
  if (canMeasure && !measuring && now >= nextMeasure) void measurePage();
  show("page", page.bytes != null ? `${mib(page.bytes)} MiB` : measuring ? "等待浏览器返回" : "浏览器未提供");
  show("pageAge", measuring ? "测量中" : page.bytes != null ? `${Math.floor((now - page.time) / 1000)} 秒前` : "");
}

const plot = $(".plot");
const cursor = $(".cursor");
const tip = $("output");
let chartTime, history = [], selected = -1;
function inspect(index) {
  const t = history[index];
  selected = t == null ? -1 : index;
  cursor.hidden = tip.hidden = selected < 0;
  if (selected < 0) return;
  const x = 100 * (index + 0.5) / history.length;
  cursor.style.left = `${x}%`;
  tip.style.left = `clamp(58px, ${x}%, 100% - 58px)`;
  tip.textContent = `#${index + 1} · ${ms(t)}`;
  tip.classList.toggle("over", t > budget);
}
plot.addEventListener("pointermove", event => {
  const rect = plot.getBoundingClientRect();
  inspect(Math.floor((event.clientX - rect.left) / rect.width * history.length));
});
plot.addEventListener("pointerleave", () => inspect(-1));
plot.addEventListener("blur", () => inspect(-1));
plot.addEventListener("keydown", event => {
  if (event.key === "Escape") inspect(-1);
  if (!history.length || !["ArrowLeft", "ArrowRight"].includes(event.key)) return;
  event.preventDefault();
  const next = selected < 0 ? history.length - 1 : selected + (event.key === "ArrowRight" ? 1 : -1);
  inspect(Math.max(0, Math.min(history.length - 1, next)));
});

function renderFrames(p, now) {
  const { lastSampleMs, intervalsMs: times } = p.frameWindow;
  const n = times.length;
  const active = lastSampleMs != null && now - lastSampleMs < 400;
  const low = n > 0 && p.fps < 60;
  show("state", !n ? "等待交互" : low ? "低于 60 FPS" : active ? "实时采样" : "最近交互");
  const state = !n ? "idle" : low ? "slow" : active ? "active" : "idle";
  if (fields.state.dataset.state !== state) fields.state.dataset.state = state;
  if (chartTime === lastSampleMs) return;
  chartTime = lastSampleMs;
  history = times;
  inspect(-1);
  const sorted = times.slice().sort((a, b) => a - b);
  const over = times.filter(t => t > budget).length;
  const p95 = sorted[Math.floor(n * 0.95)];
  show("fps", n ? p.fps.toFixed(1) : "—");
  show("p95", n ? p95.toFixed(2) : "—");
  fields.p95.classList.toggle("over", p95 > budget);
  show("interval", n ? `${p.frameIntervalMs.toFixed(2)} / ${ms(sorted[n - 1])}` : "—");
  show("slow", n ? `${over} / ${n} · ${(over * 100 / n).toFixed(1)}%` : "—");
  fields.slow.classList.toggle("over", over > 0);
  show("samples", `最近 ${n} 个间隔`);
  $(".empty").hidden = n > 0;
  const scale = 67 / Math.max(1.5 * budget, sorted[n - 1] || 0);
  const width = 240 / Math.max(1, n);
  const bar = Math.min(12, width * 0.77);
  const paths = ["", ""];
  times.forEach((t, i) => {
    const x = width * i + (width - bar) / 2;
    paths[Number(t > budget)] += `M${x.toFixed(1)} 70v-${Math.max(1, t * scale).toFixed(1)}h${bar.toFixed(1)}V70Z`;
  });
  $("#frame-fast").setAttribute("d", paths[0]);
  $("#frame-slow").setAttribute("d", paths[1]);
  $("#frame-budget").setAttribute("d", n ? `M0 ${70 - budget * scale}H240` : "");
}

function renderPaint(p) {
  const d = p.drawn, b = p.paintBreakdown, s = p.sceneSync, drag = p.nodeDrag;
  const total = s.nodesTotal + s.edgesTotal, reused = s.nodesReused + s.edgesReused;
  const parts = [b.nodesMs, b.edgesMs, b.gridMs];
  const sum = Math.max(b.totalMs, parts.reduce((a, b) => a + b, 0));
  show("paintLabel", p.frameIntervalMs ? "交互绘制 · CPU" : "绘制拆分 · CPU");
  show("paint", ms(b.totalMs));
  show("latest", ms(p.paintMs));
  for (let i = 0; i < parts.length; i++) {
    const width = sum ? `${(100 * parts[i] / sum).toFixed(1)}%` : "0%";
    if (bars[i].style.width !== width) bars[i].style.width = width;
  }
  show("nodes", ms(b.nodesMs));
  show("edges", ms(b.edgesMs));
  show("grid", ms(b.gridMs));
  show("budget", p.paintMsEma ? `${ms(p.paintMsEma)} / ${(p.paintMsEma / budget * 100).toFixed(1)}%` : "—");
  show("build", ms(b.edgeBuildMs));
  show("submit", ms(b.edgeSubmitMs));
  show("sync", `${p.syncMs.toFixed(2)} / ${ms(p.syncMsEma)}`);
  show("reuse", total ? `复用 ${(100 * reused / total).toFixed(2)}%` : "—");
  show("rebuilt", `${s.nodesRebuilt + s.edgesRebuilt} / ${s.nodesRemoved + s.edgesRemoved}`);
  show("sceneReuse", `${s.nodesReused} / ${s.edgesReused}`);
  show("cache", `${p.cache.textEntries} / ${p.cache.layouts}`);
  show("images", String(p.cache.images));
  show("zoom", `缩放 ${(p.zoom * 100).toFixed(1)}%`);
  show("drawNodes", `${d.nodes} / ${s.nodesTotal}`);
  show("drawEdges", `${d.edges} / ${s.edgesTotal}`);
  show("output", `${d.textLines} / ${d.paths}`);
  show("batches", String(d.nodeBatches));
  show("drawReuse", `${d.reusedNodes} / ${d.reusedEdges}`);
  show("level", p.detailLevel);
  show("dragCount", drag.intervalCount ? `${drag.fps.toFixed(1)} FPS` : "暂无拖动");
  show("dragFps", drag.intervalCount ? `${drag.fps.toFixed(1)} FPS` : "—");
  show("dragP95", drag.intervalCount ? ms(drag.p95IntervalMs) : "—");
  show("dragBatches", drag.intervalCount ? String(drag.nodeBatches) : "—");
  show("dragReuse", drag.intervalCount ? `${drag.reusedNodes} / ${drag.reusedEdges}` : "—");
}

if (globalThis.PerformanceObserver?.supportedEntryTypes?.includes("longtask")) {
  let count = 0, longest = 0;
  const observer = new PerformanceObserver(list => {
    for (const entry of list.getEntries()) {
      count++;
      longest = Math.max(longest, entry.duration);
    }
    show("tasks", `${count} 次长任务`);
    show("longest", ms(longest));
  });
  observer.observe({ type: "longtask", buffered: true });
  show("tasks", "0 次长任务");
} else {
  show("tasks", "浏览器未提供");
}

const record = $("#perf-record");
const download = $("#perf-export");
const report = $(".report");
const status = $("#perf-status");
const compare = $("#perf-compare");
const file = $("#perf-file");
const comparison = $(".comparison");
const timeline = $(".timeline svg");
const actions = { pan: "平移", zoom: "缩放", dragNodes: "拖动", marquee: "框选", connect: "连线" };
let buckets = [], binIndex = -1;
function inspectRecording(index) {
  const frame = buckets[index];
  binIndex = index;
  const x = (index + 0.5) * 240 / buckets.length;
  timeline.children[2].setAttribute("d", index < 0 ? "" : `M${x} 0v46`);
  if (index < 0) {
    show("peak", ms(lastRecording.summary.maxIntervalMs));
  } else if (frame) {
    show("peak", `${(frame.tMs / 1000).toFixed(1)}s · ${actions[frame.action]} ${ms(frame.intervalMs)}`);
  } else {
    show("peak", "此时段无交互间隔");
  }
}

// 每个时间段保留最慢的一帧，空闲段留白，避免平均值把短时卡顿抹平。
function renderTimeline(data) {
  $(".timeline").hidden = !data.summary.intervalCount;
  if (!data.summary.intervalCount) return;
  const count = Math.min(80, Math.max(24, Math.ceil(data.durationMs / 100)));
  buckets = Array(count).fill(null);
  for (const frame of data.frames) {
    if (!frame.intervalMs) continue;
    const index = Math.min(count - 1, Math.floor(frame.tMs * count / data.durationMs));
    if (!buckets[index] || frame.intervalMs > buckets[index].intervalMs) buckets[index] = frame;
  }
  const paths = ["", ""];
  const scale = 44 / Math.max(budget, data.summary.maxIntervalMs);
  buckets.forEach((frame, index) => {
    if (frame) {
      paths[Number(frame.intervalMs > budget)] += `M${index * 240 / count} 46v-${frame.intervalMs * scale}h${240 / count - 1}V46Z`;
    }
  });
  timeline.children[0].setAttribute("d", paths[0]);
  timeline.children[1].setAttribute("d", paths[1]);
  show("endTime", recordedTime(data.durationMs));
  inspectRecording(-1);
}
timeline.addEventListener("pointermove", event => {
  const rect = timeline.getBoundingClientRect();
  inspectRecording(Math.min(buckets.length - 1, Math.floor((event.clientX - rect.left) / rect.width * buckets.length)));
});
timeline.addEventListener("pointerleave", () => inspectRecording(-1));
timeline.addEventListener("blur", () => inspectRecording(-1));
timeline.addEventListener("keydown", event => {
  if (event.key === "Escape") inspectRecording(-1);
  if (!["ArrowLeft", "ArrowRight"].includes(event.key)) return;
  event.preventDefault();
  const next = binIndex + (event.key === "ArrowRight" ? 1 : -1);
  inspectRecording(Math.max(0, Math.min(buckets.length - 1, next)));
});
const clock = duration => [Math.floor(duration / 60000), Math.floor(duration / 1000) % 60]
  .map(n => String(n).padStart(2, "0")).join(":");
const recordedTime = duration => duration < 10000 ? `${(duration / 1000).toFixed(2)} s` : clock(duration);

function notify(message = "") {
  status.textContent = message;
  status.hidden = !message;
}

function start() {
  recording = new Recording(sdk, backend, page);
  lastRecording = null;
  buckets = [];
  report.hidden = true;
  record.classList.add("recording");
  record.innerHTML = `${icon("stop")}停止录制 <time>00:00</time>`;
  record.title = "约 10 分钟或 6 万帧后自动停止";
  download.disabled = true;
  notify();
  panel.scrollTop = 0;
}

function stop(automatic = false) {
  const data = recording.finish(automatic);
  recording = null;
  lastRecording = data;
  record.classList.remove("recording");
  record.title = "录制画布性能，刷新或再次录制前请先导出";
  record.innerHTML = `${icon("record")}开始录制`;
  download.disabled = false;
  download.title = "下载本次性能录制";
  const s = data.summary;
  show("duration", recordedTime(data.durationMs));
  renderTimeline(data);
  show("avg", s.fps?.toFixed(1) ?? "—");
  show("recordP95", s.p95Ms == null ? "—" : ms(s.p95Ms));
  show("ratio", s.intervalCount ? `${s.overBudgetPercent.toFixed(1)}%` : "—");
  show("note", s.intervalCount ? `${s.frameCount} 帧 · ${s.intervalCount} 个交互间隔 · ${s.overBudget} 帧超预算` :
    "没有连续交互帧。可导出内存数据，或重新录制并拖动画布。");
  notify([automatic ? "已达到 10 分钟或 6 万帧，录制已停止。" : "",
    data.droppedFrames || data.droppedEvents ? `缓冲已满，缺失 ${data.droppedFrames} 帧、${data.droppedEvents} 个事件。` : ""].join(""));
  comparison.hidden = fields.compareNote.hidden = true;
  compare.disabled = !s.intervalCount;
  report.hidden = false;
  report.open = true;
  panel.scrollTop = 0;
}

record.addEventListener("click", () => {
  try {
    if (recording) stop();
    else start();
  } catch (error) {
    notify(`无法切换录制，请稍后重试。${error.message ?? error}`);
  }
});
download.addEventListener("click", () => {
  if (lastRecording && !recording) downloadRecording(lastRecording);
});
compare.addEventListener("click", () => file.click());
file.addEventListener("change", async () => {
  const selectedFile = file.files[0];
  if (!selectedFile) return;
  file.value = "";
  const current = lastRecording;
  try {
    const baseline = await readBaseline(selectedFile);
    if (current !== lastRecording || recording) return;
    for (const [key, metric, digits] of [["Fps", "fps", 1], ["P95", "p95Ms", 2]]) {
      const before = baseline.summary[metric], after = current.summary[metric];
      const diff = (after - before) / before * 100;
      const better = metric === "fps" ? diff > 0 : diff < 0;
      show("old" + key, before.toFixed(digits));
      show("new" + key, after.toFixed(digits));
      show("diff" + key, `${diff > 0 ? "+" : ""}${diff.toFixed(1)}%`);
      fields["diff" + key].className = Math.abs(diff) < 0.05 ? "" : better ? "better" : "over";
    }
    comparison.hidden = false;
    show("compareNote", baseline.workload === workload(current)
      ? "FPS 越高越好，P95 帧间隔越低越好。请对比相同的操作。"
      : "两次的视口、场景或操作类型不同，百分比仅供参考。");
  } catch (error) {
    comparison.hidden = true;
    show("compareNote", error instanceof SyntaxError || error instanceof TypeError ? "请选择有效的性能录制 JSON" : error.message);
  }
  fields.compareNote.hidden = false;
});

function refresh() {
  if (document.hidden || (panel.hidden && !recording)) return;
  if (globalThis.__FLOW_STUDIO_READY__ && globalThis.wasmBindings?.FlowSdk) {
    const canvas = document.querySelector("canvas");
    if (!sdk) {
      sdk = new wasmBindings.FlowSdk();
      backend = canvas.getContext("webgpu") ? "WebGPU" : canvas.getContext("webgl2") ? "WebGL 2" : "GPUI";
      show("backend", backend);
      record.disabled = false;
    }
    const p = sdk.getPerformance();
    const now = performance.now();
    if (recording) {
      const time = record.querySelector("time");
      const duration = clock(recording.elapsed);
      if (time.textContent !== duration) time.textContent = duration;
      if (recording.tick(p)) stop(true);
    }
    if (!panel.hidden) {
      renderMemory(p.wasmMemoryBytes, now);
      renderFrames(p, now);
      renderPaint(p);
      show("pixels", `${canvas.width} × ${canvas.height} · ${devicePixelRatio.toFixed(2)}×`);
    }
  }
  timer = setTimeout(refresh, panel.hidden ? 1000 : 250);
}

function syncVisibility() {
  clearTimeout(timer);
  nextHeap = 0;
  refresh();
}
new MutationObserver(syncVisibility).observe(panel, { attributes: true, attributeFilter: ["hidden"] });
document.addEventListener("visibilitychange", () => {
  recording?.mark(document.hidden ? "hidden" : "visible");
  syncVisibility();
});
syncVisibility();
