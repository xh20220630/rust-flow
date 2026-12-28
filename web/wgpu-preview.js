import { mediaDocument } from "./custom-node-example.js";

const styles = document.createElement("link");
styles.rel = "stylesheet";
styles.href = "/wgpu-preview.css";
const styled = new Promise((resolve, reject) => {
  styles.onload = resolve;
  styles.onerror = () => reject(Error("无法加载预览样式"));
});
document.head.append(styles);
document.title = "Flow Studio · wgpu 画布预览";

const icons = {
  flow: '<rect x="3" y="4" width="6" height="6" rx="1.6"/><rect x="15" y="14" width="6" height="6" rx="1.6"/><path d="M6 10v5a2 2 0 0 0 2 2h7M13 4h7v6M20 4l-7 7"/>',
  fit: '<path d="M3 9V4h5m8 0h5v5m0 6v5h-5m-8 0H3v-5"/><rect x="8" y="9" width="8" height="6" rx="1"/>',
  arrow: '<path d="M19 12H4m7-7-7 7 7 7"/>',
  minus: '<path d="M5 12h14"/>',
  plus: '<path d="M5 12h14M12 5v14"/>',
  chart: '<path d="M3 13h4l3-9 4 16 3-9 1 2h3"/>',
};
const icon = key => '<svg aria-hidden="true" viewBox="0 0 24 24">' + icons[key] + '</svg>';
const root = document.createElement("main");
root.id = "gpu-preview";
root.innerHTML = `
  <header>
    <div class="brand"><i>${icon("flow")}</i><strong>Flow Studio</strong><span> / </span><b>wgpu 预览</b></div>
    <nav aria-label="切换预览场景">
      <button id="sample" aria-pressed="true">示例流程</button>
      <button id="custom" aria-pressed="false">图文节点</button>
      <button id="stress" aria-pressed="false">压力图</button>
    </nav>
    <div class="actions">
      <button id="open-file" title="读取本地 Flow Studio JSON，不修改编辑器草稿">打开画布</button>
      <input id="document-file" type="file" accept=".json,application/json" hidden>
    <a href="/">${icon("arrow")}返回编辑器</a></div>
  </header>
  <section class="surface">
    <canvas id="gpu-canvas" tabindex="0" aria-label="示例画布，可拖动节点、平移和滚轮缩放"></canvas>
    <div class="tag"><span id="engine">准备中</span><span id="graph"></span></div>
    <div id="loading" role="status">正在初始化 WebGPU…</div>
    <div class="zoom">
      <button id="minus" aria-label="缩小">${icon("minus")}</button>
      <button id="percent" title="恢复 100% 缩放">100%</button>
      <button id="plus" aria-label="放大">${icon("plus")}</button>
      <button id="fit" title="适应画布 (F)">${icon("fit")}适应画布</button>
    </div>
    <p class="help">拖动节点或空白区域 · 滚轮缩放 · 预览修改仅本页有效</p>
  </section>
  <footer>
    <div class="caption">${icon("chart")}<div><strong>GPU 提交</strong><small id="action">等待首帧</small></div></div>
    <div><small>相机写入</small><b id="camera">—</b></div>
    <div><small>几何写入</small><b id="geometry">—</b></div>
    <div><small>图集写入</small><b id="atlas">—</b></div>
    <div><small>更新节点</small><b id="nodes">—</b></div>
    <div><small>更新连线</small><b id="edges">—</b></div>
    <div><small>绘制调用</small><b id="draws">—</b></div>
  </footer>`;
document.body.append(root);
const el = id => root.querySelector("#" + id);
const canvas = el("gpu-canvas");
const write = (id, value) => {
  const text = String(value);
  if (el(id).textContent !== text) el(id).textContent = text;
};
const bytes = n => n >= 1048576 ? (n / 1048576).toFixed(2) + " MiB"
  : n >= 1024 ? (n / 1024).toFixed(1) + " KiB" : n + " B";

function fail(error) {
  el("loading").hidden = false;
  el("loading").classList.add("error");
  write("engine", "未连接");
  write("loading", String(error?.message || error) + "。请刷新预览或返回编辑器。");
}

async function start() {
  await styled;
  if (!navigator.gpu) throw Error("当前浏览器不支持 WebGPU");
  if (!window.wasmBindings) {
    await new Promise(resolve => window.addEventListener("TrunkApplicationStarted", resolve, { once: true }));
  }
  const app = await wasmBindings.WgpuCanvas.create(canvas);
  let request, operation, zoom = 1, pointer, pending, retries = 0;
  let failed = false;
  function schedule(label) {
    operation = label;
    if (!request && !failed) request = requestAnimationFrame(paint);
  }
  function flushPointer() {
    if (pending) app.drag_to(...pending);
    pending = null;
  }
  function paint() {
    request = null;
    try {
      flushPointer();
      const frame = app.draw();
      if (!frame) {
        if (++retries > 8) throw Error("GPU 表面暂时无法绘制");
        schedule(operation);
        return;
      }
      retries = 0;
      zoom = frame.zoom;
      write("percent", Math.round(zoom * 100) + "%");
      write("action", "最近一帧 · " + operation);
      write("camera", bytes(frame.camera_bytes));
      write("geometry", bytes(frame.geometry_bytes));
      write("atlas", bytes(frame.atlas_bytes));
      write("nodes", frame.nodes);
      write("edges", frame.edges);
      write("draws", frame.draws);
      frame.free();
      el("loading").hidden = true;
      write("engine", "WebGPU");
    } catch (e) {
      failed = true;
      fail(e);
    }
  }
  function resize() {
    app.resize(canvas.clientWidth, canvas.clientHeight, devicePixelRatio);
  }
  let revision = 0;
  async function load(scene, file) {
    const id = ++revision;
    try {
      const json = file ? await file.text() : scene === "custom" ? JSON.stringify(await mediaDocument()) : null;
      if (id !== revision) return;
      pointer = pending = null;
      resize();
      if (json !== null) app.load_document(json);
      else app.load(scene === "stress");
      for (const key of ["sample", "stress", "custom", "open-file"]) {
        el(key).setAttribute("aria-pressed", String(scene === key));
      }
      write("graph", app.node_count + " 个节点 · " + app.edge_count + " 条连线");
      failed = false;
      el("loading").classList.remove("error");
      schedule(file ? "打开画布" : "载入场景");
    } catch (e) {
      if (id !== revision) return;
      el("loading").hidden = false;
      el("loading").classList.add("error");
      write("loading", "无法打开画布 · " + (e?.message || e));
    }
  }
  for (const scene of ["sample", "stress", "custom"]) {
    el(scene).onclick = () => load(scene);
  }
  el("open-file").onclick = () => el("document-file").click();
  el("document-file").onchange = e => {
    const file = e.target.files[0];
    e.target.value = "";
    if (file) load("open-file", file);
  };
  el("fit").onclick = () => { app.fit(); schedule("适应画布"); };
  const changeZoom = factor => {
    app.zoom(canvas.clientWidth / 2, canvas.clientHeight / 2, factor);
    schedule("缩放");
  };
  el("minus").onclick = () => changeZoom(0.8);
  el("plus").onclick = () => changeZoom(1.25);
  el("percent").onclick = () => changeZoom(1 / zoom);
  function local(e) {
    const r = canvas.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top];
  }
  canvas.onpointerdown = e => {
    if (pointer || e.button > 1) return;
    if (e.isTrusted) canvas.setPointerCapture(e.pointerId);
    const node = app.begin(...local(e), e.button === 1);
    pointer = { id: e.pointerId, node, x: e.clientX, y: e.clientY };
    canvas.classList.add("grabbing");
    if (node) schedule("选择");
  };
  canvas.onpointermove = e => {
    if (pointer?.id !== e.pointerId || (pointer.x === e.clientX && pointer.y === e.clientY)) return;
    pointer.x = e.clientX;
    pointer.y = e.clientY;
    pending = local(e);
    schedule(pointer.node ? "拖动" : "平移");
  };
  canvas.onpointerup = canvas.onpointercancel = canvas.onlostpointercapture = e => {
    if (pointer?.id !== e.pointerId) return;
    if (e.type === "pointerup") canvas.onpointermove(e);
    flushPointer();
    app.end();
    pointer = null;
    canvas.classList.remove("grabbing");
  };
  canvas.addEventListener("wheel", e => {
    e.preventDefault();
    if (pointer) return;
    const delta = e.deltaY * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? canvas.clientHeight : 1);
    app.zoom(...local(e), Math.exp(Math.max(-0.45, Math.min(0.45, -delta * 0.0018))));
    schedule("缩放");
  }, { passive: false });
  window.addEventListener("keydown", e => {
    if (!e.ctrlKey && !e.metaKey && e.key.toLowerCase() === "f") el("fit").click();
  });
  window.addEventListener("resize", () => { resize(); schedule("调整窗口"); });
  const scene = new URLSearchParams(location.search).get("scene");
  load(["stress", "custom"].includes(scene) ? scene : "sample");
}
start().catch(fail);
