import React from "react";
import { createRoot } from "react-dom/client";
import { Excalidraw, serializeAsJSON } from "@excalidraw/excalidraw";
import "@excalidraw/excalidraw/index.css";
import "./style.css";
import { stressSettings, setupStress, initialView } from "./stress.js";
import { example, workload, manyNodes } from "./scene.js";
import { createLayer } from "./renderer.js";
import report from "./report.json";

const $ = (id) => document.getElementById(id);
const url = new URL(location.href);
const bench = url.searchParams.has("bench");
const settings = stressSettings(url);
const blank = url.searchParams.has("blank");
const key = blank ? "draft" : "example-v1";
const board = (window.whiteboard = { mode: "loading", api: null, ready: false });
const page = (params) => {
  const next = new URL(location.href);
  for (const [k, v] of Object.entries(params)) {
    if (v) next.searchParams.set(k, v);
    else next.searchParams.delete(k);
  }
  return next.href;
};
$("draft").textContent = bench ? "压力画布" : blank ? "我的白板" : "产品迭代示例";
$("other").textContent = bench ? "返回白板" : blank ? "打开示例" : "我的白板";
$("other").href = page({ bench: null, count: null, view: null, blank: !bench && !blank ? 1 : null });
$("stress").href = page({ bench: 1, blank: null, count: 10000, view: "overview" });
$("nodes").href = $("stress").href;
$("nodes").hidden = bench && url.searchParams.has("count");
if (bench) {
  $("about").textContent = "使用相同数量和视图切换渲染器，重新运行即可比较。压力画布不会读写个人草稿。";
  $("stress").hidden = $("nodes").hidden;
}
$("flow").href = page({ backend: null });
$("original").href = page({ backend: "original" });
$(FLOW_GPU ? "flow" : "original").setAttribute("aria-current", "page");

let saveState = bench ? "不保存改动" : "本地草稿";
function updateStatus(mode) {
  if (board.mode === mode) return;
  board.mode = mode;
  const fallback = mode === "fallback";
  $("saved").classList.toggle("warn", fallback);
  $("saved").textContent = fallback
    ? "已回退到 Canvas 2D"
    : mode === "preparing"
      ? "正在初始化 WebGPU…"
      : saveState;
  $("flow").textContent = fallback ? "Flow · 2D 回退" : "Flow WebGPU";
}
function saveStatus(next) {
  saveState = next;
  if (board.mode !== "fallback") $("saved").textContent = next;
}

function openDB() {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open("flow-whiteboard", 1);
    req.onupgradeneeded = () => req.result.createObjectStore("boards");
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}
function read(db, id) {
  return new Promise((resolve, reject) => {
    const req = db.transaction("boards").objectStore("boards").get(id);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}
let db, timer, pending;
function write(id, value) {
  if (!db) return;
  const tx = db.transaction("boards", "readwrite");
  tx.objectStore("boards").put(value, id);
  tx.oncomplete = () => {
    if (!pending) saveStatus("已保存到本机");
  };
  tx.onabort = () => saveStatus("保存失败，请导出文件");
}
function flush() {
  clearTimeout(timer);
  if (!pending || !db) return;
  const { elements, state, files } = pending;
  pending = null;
  const saved = JSON.parse(serializeAsJSON(elements, state, files, "local"));
  Object.assign(saved.appState, {
    scrollX: state.scrollX,
    scrollY: state.scrollY,
    zoom: state.zoom,
    theme: state.theme,
  });
  write(key, saved);
}
function onChange(elements, state, files) {
  if (!db || !board.ready) return;
  if (!pending) saveStatus("保存中…");
  pending = { elements, state, files };
  clearTimeout(timer);
  timer = setTimeout(flush, 450);
}
window.addEventListener("pagehide", flush);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) flush();
});
document.querySelector(".bar").addEventListener("click", flush);

const stress =
  bench && url.searchParams.has("count") ? setupStress(board, settings, page, details) : null;
function details() {
  stress?.showResults();
  const stats = window.__flow?.stats;
  const count = board.api?.getSceneElements().length ?? 0;
  $("current").textContent =
    board.mode === "flow"
      ? "Flow WebGPU　·　" +
        count +
        " 个元素　·　最近一帧 " +
        stats.sprites +
        " 个实例，上传 " +
        stats.uploads +
        " 张纹理，更新 " +
        stats.instanceBytes +
        " 字节实例数据。累计回退 " +
        stats.fallbacks +
        " 帧。"
      : "Canvas 2D　·　" +
        count +
        " 个元素" +
        (board.mode === "fallback" ? "　·　WebGPU 不可用或图集容量不足" : "　·　原版渲染");
  if (stats && board.mode === "flow") {
    $("current").append(
      document.createElement("br"),
      "引擎加载 " +
        stats.wasmMs.toFixed(1) +
        " ms · WebGPU " +
        stats.gpuMs.toFixed(1) +
        " ms · 图集 " +
        (stats.capacity / 1048576).toFixed(2) +
        " MiB",
    );
  }
  if (board.readyMs)
    $("current").append(
      document.createElement("br"),
      "本页就绪 " +
        Math.round(board.readyMs) +
        " ms" +
        (stats?.firstSubmit ? " · 首次内容提交 " + Math.round(stats.firstSubmit) + " ms" : ""),
    );
  const rows = report.rows
    .map((r) => "<tr><td>" + r.name + "</td><td>" + r.original + "</td><td>" + r.flow + "</td></tr>")
    .join("");
  $("report").innerHTML = rows
    ? "<h3>上轮基准 · 1,200 混合元素</h3><table><thead><tr><th>基准操作</th><th>原版</th><th>Flow</th></tr></thead><tbody>" +
      rows +
      "</tbody></table><p>" +
      report.note +
      "</p>"
    : "";
  if (FLOW_GPU && !stress) {
    const info = document.createElement("p");
    info.textContent =
      "本轮启动复测 · 1,200 个混合元素，5 轮取中位数。Flow 冷启动 751 → 716 ms，再次访问 516 → 352 ms，图集 96 → 16 MiB。";
    $("report").prepend(info);
  }
  $("diagnostics").showModal();
  $("diagnostics").scrollTop = 0;
}
$("details").onclick = details;

async function initLayer() {
  if (FLOW_GPU) {
    try {
      window.__flow = await createLayer(updateStatus);
      updateStatus("preparing");
    } catch (error) {
      console.warn("Flow WebGPU 初始化失败", error);
      updateStatus("fallback");
    }
  } else updateStatus("original");
}

async function start() {
  const layer = initLayer();
  let initial, libraryItems;
  if (!bench) {
    try {
      db = await openDB();
      [initial, libraryItems] = await Promise.all([read(db, key), read(db, "library")]);
    } catch {
      saveStatus("本地存储不可用");
    }
  }
  const fit = !initial && !bench && !blank;
  if (bench && settings.count > 1200) {
    const loading = $("root").firstElementChild;
    const scene = await manyNodes(
      settings.count,
      (n) =>
        (loading.textContent =
          "正在创建 " + n.toLocaleString() + " / " + settings.count.toLocaleString() + " 个节点"),
    );
    loading.textContent = "正在布局 " + settings.count.toLocaleString() + " 个节点…";
    initial = {
      elements: scene.elements,
      appState: { viewBackgroundColor: "#fff", ...initialView(scene, settings.view) },
    };
  }
  const initialData = initial || {
    elements: bench ? workload() : blank ? [] : example(),
    appState: { viewBackgroundColor: "#ffffff", zoom: { value: 1 }, scrollX: 0, scrollY: 0 },
  };
  if (libraryItems) initialData.libraryItems = libraryItems;
  await layer;
  const connected = window.__flow?.connect();
  createRoot($("root")).render(
    <Excalidraw
      langCode="zh-CN"
      autoFocus
      initialData={initialData}
      UIOptions={{ canvasActions: { toggleTheme: true } }}
      onChange={onChange}
      onLibraryChange={(items) => write("library", items)}
      excalidrawAPI={(api) => {
        board.api = api;
        requestAnimationFrame(() =>
          requestAnimationFrame(async () => {
            if (fit)
              api.scrollToContent(api.getSceneElements(), {
                fitToViewport: true,
                viewportZoomFactor: 0.76,
                animate: false,
              });
            await connected;
            board.ready = true;
            board.readyMs = performance.now();
            stress?.attach();
          }),
        );
      }}
    />,
  );
}
start().catch((error) => {
  console.error(error);
  $("root").textContent = "画布启动失败，请刷新后重试";
});
