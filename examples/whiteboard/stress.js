import { CaptureUpdateAction, newElementWith } from "@excalidraw/excalidraw";

const $ = (id) => document.getElementById(id);
const raf = () => new Promise((resolve) => requestAnimationFrame(resolve));
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const sizes = [1200, 10000, 50000, 100000];

export function stressSettings(url) {
  const count = Number(url.searchParams.get("count"));
  return {
    count: sizes.includes(count) ? count : 1200,
    view: url.searchParams.get("view") === "detail" ? "detail" : "overview",
  };
}

export function initialView(scene, view) {
  const { clientWidth: w, clientHeight: h } = $("root");
  const zoom =
    view === "detail"
      ? 1.5
      : Math.max(0.1, Math.min(1, (w - 60) / scene.width, (h - 122) / scene.height));
  return {
    zoom: { value: zoom },
    scrollX: (w / zoom - scene.width) / 2,
    scrollY: (h / zoom - scene.height) / 2 + 9 / zoom,
  };
}

function summary(times) {
  const intervals = times.slice(1).map((v, i) => v - times[i]);
  if (!intervals.length) return null;
  const fps = (1000 * intervals.length) / (times.at(-1) - times[0]);
  const p95 = intervals.sort((a, b) => a - b)[Math.ceil(0.95 * intervals.length) - 1];
  return { fps: +fps.toFixed(1), p95: +p95.toFixed(1), frames: times.length };
}

export function setupStress(board, settings, page, show) {
  const { count, view } = settings;
  $("stressbar").hidden = false;
  $("scale").value = String(count);
  $("scale").onchange = () => location.assign(page({ count: $("scale").value, view: "overview" }));
  $("views").hidden = count === 1200;
  $("views").style.display = count === 1200 ? "none" : "";
  for (const v of ["overview", "detail"]) {
    $(v).setAttribute("aria-pressed", String(v === view));
    $(v).onclick = () => location.assign(page({ view: v }));
  }
  $("density").textContent = "正在准备场景…";
  const key = () =>
    [
      "flow-stress-v1",
      count,
      view,
      $("root").clientWidth,
      $("root").clientHeight,
      devicePixelRatio,
    ].join("/");
  let latest;
  function showResults() {
    const table = $("samples");
    table.replaceChildren();
    let results = {};
    try {
      results = JSON.parse(localStorage.getItem(key()) || "{}");
    } catch {}
    if (latest && latest.key === key()) results[latest.mode] = latest;
    if (!results.flow && !results.original) return;
    const h = document.createElement("h3");
    h.textContent =
      "本机实测 · " + count.toLocaleString() + " 元素 · " + (view === "detail" ? "局部" : "全景");
    const t = document.createElement("table");
    for (const row of [
      ["操作", "原版", "Flow"],
      ...["pan", "drag", "zoom"].map((op, i) => [
        ["平移", "拖动", "缩放"][i],
        ...["original", "flow"].map((mode) => {
          const data = results[mode]?.[op];
          return data ? data.fps + " / " + data.p95 : "—";
        }),
      ]),
    ]) {
      const tr = t.insertRow();
      for (const cell of row) tr.insertCell().textContent = cell;
    }
    const note = document.createElement("p");
    note.textContent =
      "重绘 FPS / P95 毫秒。只对比相同窗口尺寸下最近一次测试。切换顶部渲染器后可再次运行。";
    table.append(h, t, note);
  }

  function attach() {
    const api = board.api;
    const ctx = document.querySelector("canvas.static").getContext("2d");
    const transform = ctx.setTransform;
    const live = [];
    let capture = null,
      active = false,
      dirty = true,
      errorText = "",
      abort = false;
    // 仅观测此压力画布的静态重绘，避免把工具栏和选区闪烁计成绘制帧。
    ctx.setTransform = function (...args) {
      if (args.length === 6 && args[0] === 1 && args[3] === 1) {
        const now = performance.now();
        if (now - live.at(-1) > 400 && !active) live.length = 0;
        live.push(now);
        if (live.length > 90) live.shift();
        capture?.push(now);
        dirty = true;
      }
      return transform.apply(this, args);
    };
    function refresh() {
      if (!dirty) return;
      dirty = false;
      const n = api.getSceneElements().length;
      const stats = window.__flow?.stats;
      const current = summary(live);
      $("density").textContent =
        n.toLocaleString() +
        " 个元素" +
        (board.mode === "flow"
          ? " · " + stats.sprites.toLocaleString() + " 个可见实例"
          : " · Canvas 2D");
      $("live").textContent =
        errorText || (current ? current.fps + " FPS　P95 " + current.p95 + " ms" : "等待连续操作");
    }
    refresh();
    setInterval(refresh, 400);
    const initial = api.getAppState();
    const camera = { scrollX: initial.scrollX, scrollY: initial.scrollY, zoom: initial.zoom };
    const canvas = document.querySelector("canvas.interactive");
    const rect = () => canvas.getBoundingClientRect();
    const pointer = (type, x, y) =>
      canvas.dispatchEvent(
        new PointerEvent(type, {
          clientX: x,
          clientY: y,
          button: 0,
          buttons: type === "pointerup" ? 0 : 1,
          pointerId: 1,
          pointerType: "mouse",
          isPrimary: true,
          bubbles: true,
          cancelable: true,
        }),
      );
    const reset = () =>
      api.updateScene({ appState: { ...camera, selectedElementIds: {}, shouldCacheIgnoreZoom: false } });
    const tool = (type) => api.setActiveTool({ type });
    async function run() {
      if (active || board.mode === "fallback") throw Error("请等待 WebGPU 恢复后再试");
      if (api.getSceneElements().length !== count) throw Error("场景已修改，请刷新压测页");
      const mode = board.mode;
      const startKey = key();
      const fallbacks = window.__flow?.stats.fallbacks;
      const amount = count >= 50000 ? 20 : count === 10000 ? 30 : 60;
      const result = { mode, key: startKey, amount, count, view };
      const node =
        count === 1200
          ? api.getSceneElements()[619]
          : api.getSceneElements()[
              Math.floor(Math.sqrt(count) / 2) * Math.ceil(Math.sqrt(count)) +
                Math.floor(Math.sqrt(count) / 2)
            ];

      const { top, left, width, height } = rect();
      const sx = left + (node.x + node.width / 2 + camera.scrollX) * camera.zoom.value;
      const sy = top + (node.y + node.height / 2 + camera.scrollY) * camera.zoom.value;
      const starting = new Map();
      for (const el of api.getSceneElements()) starting.set(el.id, { x: el.x, y: el.y });
      active = true;
      errorText = "";
      abort = false;
      $("root").classList.add("running");
      $("run").title = "点击停止压测";
      try {
        for (const action of ["pan", "drag", "zoom"]) {
          $("run").textContent = { pan: "平移", drag: "拖动", zoom: "缩放" }[action] + " · 停止";
          reset();
          tool(action === "pan" ? "hand" : "selection");
          await delay(180);
          const zooming = action === "zoom";
          if (!zooming) pointer("pointerdown", sx, sy);
          await raf();
          // 全景下命中容差可能覆盖相邻节点，跟踪编辑器实际选中的对象。
          const selected = api.getAppState().selectedElementIds;
          const target = action === "drag" ? api.getSceneElements().find((e) => selected[e.id]) : null;
          const originalX = target?.x;
          let changed = false;
          live.length = 0;
          try {
            for (let i = -5; i < amount; i++) {
              if (abort) throw Error("已停止压测");
              if (i === 0) capture = [];
              const prev = capture?.length;
              const phase = (2 * Math.PI * (i + 1)) / amount;
              if (zooming) {
                const factor = 1 + 0.35 * (1 - Math.cos(phase));
                const z = camera.zoom.value * factor;
                const delta = 1 / z - 1 / camera.zoom.value;
                api.updateScene({
                  appState: {
                    zoom: { value: z },
                    scrollX: camera.scrollX + (width / 2) * delta,
                    scrollY: camera.scrollY + (height / 2) * delta,
                    shouldCacheIgnoreZoom: true,
                  },
                });
              } else {
                pointer(
                  "pointermove",
                  sx + Math.round(38 * Math.sin(phase)),
                  sy + Math.round(22 * Math.sin(2 * phase)),
                );
              }
              await raf();
              for (let timeout = 0; capture && prev === capture.length && timeout < 3; timeout++)
                await raf();
              const state = api.getAppState();
              if (action === "pan") changed ||= Math.abs(state.scrollX - camera.scrollX) > 1;
              else if (zooming) changed ||= Math.abs(state.zoom.value - camera.zoom.value) > 0.01;
              else
                changed ||=
                  !!target &&
                  Math.abs(api.getSceneElements().find((el) => el.id === target.id)?.x - originalX) > 1;
            }
            result[action] = summary(capture);
            if (!changed || !result[action] || result[action].frames < amount * 0.7)
              throw Error(
                "有效重绘不足 " + action + " " + capture.length + "/" + amount + " 变化 " + changed,
              );
          } finally {
            capture = null;
            if (!zooming) {
              pointer("pointermove", sx, sy);
              pointer("pointerup", sx, sy);
            }
          }
          if (board.mode !== mode || window.__flow?.stats.fallbacks !== fallbacks || key() !== startKey)
            throw Error("视口或渲染后端发生变化，请重试");
        }
        latest = result;
        try {
          const old = JSON.parse(localStorage.getItem(startKey) || "{}");
          localStorage.setItem(startKey, JSON.stringify({ ...old, [mode]: result }));
        } catch {}
        return result;
      } finally {
        active = false;
        // 低倍率下指针取整或中途停止都会留下坐标偏差。还原进入压测时的位置。
        const current = api.getSceneElements();
        const changed = (el) => {
          const p = starting.get(el.id);
          return p && (el.x !== p.x || el.y !== p.y);
        };
        if (current.some(changed)) {
          api.updateScene({
            elements: current.map((el) => (changed(el) ? newElementWith(el, starting.get(el.id)) : el)),
            captureUpdate: CaptureUpdateAction.NEVER,
          });
        }
        $("root").classList.remove("running");
        $("run").title = "";
        reset();
        tool("selection");
        $("run").disabled = false;
        $("run").textContent = "运行压测";
      }
    }
    board.run = run;
    $("run").disabled = false;
    $("run").onclick = async () => {
      if (active) {
        abort = true;
        return;
      }
      try {
        await run();
        show();
      } catch (error) {
        errorText = error.message;
        $("live").textContent = errorText;
      }
    };
  }
  return { attach, showResults };
}
