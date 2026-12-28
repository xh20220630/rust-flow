#!/usr/bin/env node
/**
 * 压力场景拖动性能基准。
 *
 * 运行前先 `trunk build`，然后：
 *   node web/tests/stress-performance.mjs
 * 1440×900 无头 Chrome/SwiftShader 切到 2560 节点（2048 个 VNode 自定义样式）、3768 条边，拖动 n1 72 步，
 * 同时采样 rAF 帧间隔与 sdk.getPerformance()。可用 FLOW_CHROME_PROXY 指定代理，
 * FLOW_PERF_OUTPUT 指定输出 JSON 文件名（默认 stress-performance.json，- 仅输出到终端）。
 * FLOW_PERF_DETAIL=1 会先围绕目标节点放大到完整 VNode 细节，再执行相同拖动。
 * FLOW_PERF_VERIFY_LAYER=1 在全景下比较拖动及松手后的静态区域，用于单独回归。
 * FLOW_PERF_VERIFY_RECORDING=1 录制 160 步，下载 JSON 并重新导入核对结果。
 * FLOW_PERF_RUNS=5 每次重启 Chrome，最后输出各项中位数。
 * FLOW_PERF_PROBE=1 每帧派发一步并记录 GPU 提交，独立于常规 CDP 压测。
 * FLOW_PERF_MOTION=1 按固定节奏依次拖动、平移和缩放，逐组统计实际帧间隔。
 * FLOW_PERF_TRANSITIONS=1 连续切换拖动、平移和滚轮缩放，每轮交换拖动和平移的顺序。
 * FLOW_PERF_ZOOM_TRACE=录制文件路径 按录制时间在画布中心重放压力图的缩放输入。
 * FLOW_PERF_SWITCHES=3 每轮往返压力图 3 次，单列首次进入、重复进入和退出。
 */

import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { probeDrag } from "./drag-probe.mjs";
import { probeMotion } from "./motion-probe.mjs";
import { probeTransitions, summarizeTransitions } from "./transition-probe.mjs";
import { measureSwitches, summarizeSwitches } from "./switch-probe.mjs";
import { readZoomTrace, replayZoom } from "./zoom-trace.mjs";

const trace = process.env.FLOW_PERF_ZOOM_TRACE
  ? readZoomTrace(JSON.parse(fs.readFileSync(process.env.FLOW_PERF_ZOOM_TRACE, "utf8")))
  : null;
const switches = Number(process.env.FLOW_PERF_SWITCHES ?? 0);
const motion = process.env.FLOW_PERF_MOTION === "1";
const transitions = process.env.FLOW_PERF_TRANSITIONS === "1";
if (transitions && (motion || trace || switches || process.env.FLOW_PERF_PROBE === "1")) {
  throw new Error("FLOW_PERF_TRANSITIONS 请单独运行");
}
if (motion && (trace || switches || process.env.FLOW_PERF_PROBE === "1")) {
  throw new Error("FLOW_PERF_MOTION 请单独运行");
}
if (!Number.isSafeInteger(switches) || switches < 0 || (trace && switches)) {
  throw new Error("FLOW_PERF_SWITCHES 应为非负整数，不能与缩放回放同时使用");
}
const { width, height, deviceScaleFactor } = trace ?? (switches || motion || transitions
  ? { width: 2560, height: 1279, deviceScaleFactor: 1 }
  : { width: 1440, height: 900, deviceScaleFactor: 1 });

const ROOT = path.resolve(process.cwd());
const DIST = path.join(ROOT, "dist");
const OUT_DIR = path.join(ROOT, "target", "screenshots");
const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".ttf": "font/ttf",
  ".png": "image/png",
};
const chromePath = [
  process.env.CHROME_PATH,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((candidate) => candidate && fs.existsSync(candidate));
if (!chromePath) throw new Error("找不到 Chrome/Chromium；请设置 CHROME_PATH");

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const port = server.address().port;
      server.close(() => resolve(port));
    });
  });
}

function startStaticServer(port) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((request, response) => {
      const pathname = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
      const relative = pathname === "/" ? "index.html" : pathname.replace(/^\/+/, "");
      const file = path.resolve(DIST, relative);
      if (!file.startsWith(DIST)) {
        response.writeHead(403);
        response.end();
        return;
      }
      fs.readFile(file, (error, data) => {
        if (error) {
          response.writeHead(404);
          response.end();
          return;
        }
        response.writeHead(200, {
          "Content-Type": MIME[path.extname(file)] ?? "application/octet-stream",
          "Cache-Control": "no-store",
          "Cross-Origin-Opener-Policy": "same-origin",
          "Cross-Origin-Embedder-Policy": "require-corp",
        });
        response.end(data);
      });
    });
    server.once("error", reject);
    server.listen(port, "127.0.0.1", () => resolve(server));
  });
}

async function waitForTarget(port, timeoutMs = 30000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const page = targets.find((target) => target.type === "page" && target.webSocketDebuggerUrl);
      if (page) return page;
    } catch {
      // Chrome 还没有开始监听 DevTools。
    }
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
  throw new Error("Chrome DevTools target 未就绪");
}

class Cdp {
  constructor(url) {
    this.nextId = 1;
    this.pending = new Map();
    this.events = [];
    this.socket = new WebSocket(url);
  }

  async connect() {
    await new Promise((resolve, reject) => {
      this.socket.addEventListener("open", resolve, { once: true });
      this.socket.addEventListener("error", reject, { once: true });
    });
    this.socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      if (message.id) {
        const pending = this.pending.get(message.id);
        if (!pending) return;
        this.pending.delete(message.id);
        if (message.error) pending.reject(new Error(`${pending.method}: ${message.error.message}`));
        else pending.resolve(message.result);
      } else {
        this.events.push(message);
      }
    });
    this.socket.addEventListener("close", () => {
      for (const pending of this.pending.values()) pending.reject(new Error("CDP socket closed"));
      this.pending.clear();
    });
  }

  call(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = this.nextId++;
      this.pending.set(id, { resolve, reject, method });
      this.socket.send(JSON.stringify({ id, method, params }));
    });
  }

  async evaluate(expression) {
    const result = await this.call("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    });
    if (result.exceptionDetails) {
      for (const event of this.events.slice(-20)) {
        if (event.method === "Runtime.consoleAPICalled" || event.method === "Runtime.exceptionThrown") {
          console.error("[CDP event]", JSON.stringify(event.params).slice(0, 3000));
        }
      }
      throw new Error(
        `页面脚本异常：${result.exceptionDetails.exception?.description ?? result.exceptionDetails.text}`,
      );
    }
    return result.result?.value;
  }

  close() {
    this.socket.close();
  }
}

async function capture(cdp, name) {
  let bytes;
  for (let attempt = 0; attempt < 20; attempt += 1) {
    const shot = await cdp.call("Page.captureScreenshot", { format: "png", captureBeyondViewport: false });
    bytes = Buffer.from(shot.data, "base64");
    if (bytes.length > 12000) break;
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  const file = path.join(OUT_DIR, `${name}.png`);
  fs.writeFileSync(file, bytes);
  return file;
}

async function waitForPageContext(cdp) {
  for (let attempt = 0; attempt < 120; attempt += 1) {
    try {
      return await cdp.evaluate(`(async () => {
        const started = Date.now();
        while (!(globalThis.wasmBindings?.FlowSdk && globalThis.__FLOW_STUDIO_READY__)) {
          if (Date.now() - started > 90000) throw new Error("Flow Studio 初始化超时");
          await new Promise((resolve) => setTimeout(resolve, 100));
        }
        return { ready: true, url: location.href };
      })()`);
    } catch (error) {
      if (!/default execution context/i.test(String(error.message))) throw error;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  }
  throw new Error("页面执行上下文未就绪");
}

async function verifyRecording(cdp, directory) {
  await cdp.call("Page.setDownloadBehavior", { behavior: "allow", downloadPath: directory });
  await cdp.evaluate(`(() => {
    document.querySelector("#perf-record").click();
    const button = document.querySelector("#perf-export");
    if (button.disabled || document.querySelector(".comparison").getClientRects().length ||
        document.querySelector(".plot .empty").getClientRects().length) throw Error("录制结果状态异常");
    button.click();
  })()`);
  let name;
  for (let i = 0; i < 60 && !name; i++) {
    await new Promise(resolve => setTimeout(resolve, 100));
    name = fs.readdirSync(directory).find(n => n.startsWith("flow-perf-") && n.endsWith(".json"));
  }
  if (!name) throw new Error("未下载录制文件");
  const file = path.join(directory, name);
  const data = JSON.parse(fs.readFileSync(file, "utf8"));
  const times = data.frames.map(f => f.intervalMs).filter(t => t != null).sort((a, b) => a - b);
  const fps = 1000 * times.length / times.reduce((a, b) => a + b, 0);
  if (data.format !== "flow-studio.performance/v1" || times.length <= 120 ||
      data.summary.intervalCount !== times.length || Math.abs(data.summary.fps - fps) > 0.001 ||
      data.summary.p95Ms !== times[Math.floor(times.length * 0.95)] ||
      data.droppedFrames || data.droppedEvents || data.samples.length < 3 ||
      !data.samples.every(s => s.memory.wasmBytes > 0) || !data.byAction.dragNodes ||
      !data.events.some(e => e.action === "pointerUp") ||
      !data.frames.every((f, i) => f.tMs >= (data.frames[i - 1]?.tMs ?? 0) && f.tMs <= data.durationMs &&
        f.paintMs >= 0 && f.totalNodes === 2560 && !("title" in f))) {
    throw new Error("录制时间轴、逐帧数据或汇总异常 " + JSON.stringify(data.summary));
  }
  const { root } = await cdp.call("DOM.getDocument");
  const { nodeId } = await cdp.call("DOM.querySelector", { nodeId: root.nodeId, selector: "#perf-file" });
  await cdp.call("DOM.setFileInputFiles", { nodeId, files: [file] });
  await cdp.evaluate(`(async () => {
    const end = performance.now() + 3000;
    while (document.querySelector(".comparison").hidden && performance.now() < end) {
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    const read = key => document.querySelector('[data-field="' + key + '"]').textContent;
    if (read("diffFps") !== "0.0%" || read("diffP95") !== "0.0%") throw Error("同一份录制的对比应为零");
  })()`);
  console.log("RECORDING", JSON.stringify(data.summary));
}

async function runOnce(index) {
  if (!fs.existsSync(path.join(DIST, "index.html"))) {
    throw new Error("dist/index.html 不存在；请先运行 trunk build");
  }
  if (process.env.FLOW_PERF_OUTPUT !== "-" || process.env.FLOW_PERF_SCREENSHOT) {
    fs.mkdirSync(OUT_DIR, { recursive: true });
  }
  const serverPort = await freePort();
  const debugPort = await freePort();
  const server = await startStaticServer(serverPort);
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "flow-stress-perf-"));
  const chrome = spawn(
    chromePath,
    [
      "--headless=new",
      `--remote-debugging-port=${debugPort}`,
      `--user-data-dir=${profile}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-features=Translate",
      "--hide-scrollbars",
      `--window-size=${width},${height}`,
      "--enable-unsafe-swiftshader",
      "about:blank",
    ],
    { stdio: "ignore" },
  );
  let cdp;
  try {
    const target = await waitForTarget(debugPort);
    cdp = new Cdp(target.webSocketDebuggerUrl);
    await cdp.connect();
    await cdp.call("Runtime.enable");
    await cdp.call("Page.enable");
    await cdp.call("Emulation.setDeviceMetricsOverride", {
      width, height, deviceScaleFactor,
      mobile: false,
    });
    // 先设置视口再导航，避免在 Chrome 启动时的空白文档上等待 WASM。
    const navigation = await cdp.call("Page.navigate", { url: `http://127.0.0.1:${serverPort}/` });
    if (navigation.errorText) throw new Error(navigation.errorText);
    console.log("ready:", JSON.stringify(await waitForPageContext(cdp)));

    const mouse = async (type, x, y, extra = {}) =>
      cdp.call("Input.dispatchMouseEvent", { type, x, y, ...extra });
    const click = async (x, y) => {
      await mouse("mouseMoved", x, y, { button: "none", buttons: 0 });
      await mouse("mousePressed", x, y, { button: "left", buttons: 1, clickCount: 1 });
      await mouse("mouseReleased", x, y, { button: "left", buttons: 0, clickCount: 1 });
    };

    // 右上角的「压力测试」按钮。
    if (switches) return await measureSwitches(cdp, () => click(width - 69, 33), switches);
    await click(width - 69, 33);
    const stress = await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      const deadline = Date.now() + 30000;
      let last;
      while (Date.now() < deadline) {
        const g = sdk.getGraph();
        last = { nodes: g.nodes.length, edges: g.edges.length, viewport: g.viewport, selection: g.selection };
        if (g.nodes.length === 2560 && g.edges.length === 3768) {
          const n = g.nodes[0];
          last.first = { id: n.id, x: n.x, y: n.y, width: n.width, height: n.height };
          return last;
        }
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      throw new Error("压力测试没有打开：" + JSON.stringify(last));
    })()`);
    console.log("stress:", JSON.stringify(stress));

    await new Promise((resolve) => setTimeout(resolve, 1200));
    if (transitions) {
      const detail = process.env.FLOW_PERF_DETAIL === "1";
      const result = await cdp.evaluate(`(${probeTransitions.toString()})(${index % 2 === 1}, ${detail})`);
      console.log("TRANSITION_RUN", JSON.stringify(summarizeTransitions([result])));
      return result;
    }
    if (motion) {
      const result = await cdp.evaluate(`(${probeMotion.toString()})()`);
      console.log("MOTION", JSON.stringify(result));
      return result;
    }
    if (trace) {
      const result = await cdp.evaluate(`(${replayZoom.toString()})(${JSON.stringify(trace)})`);
      console.log("ZOOM", JSON.stringify(result));
      return result;
    }
    if (process.env.FLOW_PERF_PROBE === "1") {
      const probe = await cdp.evaluate(`(${probeDrag.toString()})()`);
      console.log("PROBE", JSON.stringify(probe));
      return probe;
    }
    if (process.env.FLOW_PERF_DETAIL === "1") {
      const { first, viewport } = stress;
      const x = (first.x + first.width / 2) * viewport.zoom + viewport.x;
      const y = (first.y + first.height / 2) * viewport.zoom + viewport.y + 64;
      for (let step = 0; step < 9; step += 1) {
        await mouse("mouseWheel", x, y, { deltaX: 0, deltaY: 160, modifiers: 2 });
        await new Promise((resolve) => setTimeout(resolve, 160));
      }
      await new Promise((resolve) => setTimeout(resolve, 800));
    }
    const targetInfo = await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      const g = sdk.getGraph();
      const n = g.nodes.find((entry) => entry.id === ${JSON.stringify(stress.first.id)}) ?? g.nodes[0];
      const vp = g.viewport;
      return {
        id: n.id,
        x: n.x,
        y: n.y,
        width: n.width,
        height: n.height,
        zoom: vp.zoom,
        sx: (n.x + n.width / 2) * vp.zoom + vp.x,
        sy: (n.y + n.height / 2) * vp.zoom + vp.y + 64,
        visibility: document.visibilityState,
      };
    })()`);
    console.log("drag target:", JSON.stringify(targetInfo));
    if (process.env.FLOW_PERF_DETAIL === "1" && targetInfo.zoom < 1) {
      throw new Error("放大后没有进入完整细节视图");
    }
    if (process.env.FLOW_PERF_SCREENSHOT) {
      await capture(cdp, "stress-expanded-fit");
    }

    const record = process.env.FLOW_PERF_VERIFY_RECORDING === "1";
    if (record) await cdp.evaluate('document.querySelector("#perf-record").click()');
    await cdp.evaluate(`(() => {
      const p = { frames: [], moves: [], stop: false };
      // CDP 的发送间隔可能大于请求的 6 ms，单独测量页面实际收到的移动事件。
      p.onMove = event => {
        if (event.buttons & 1) p.moves.push(performance.now());
      };
      window.addEventListener("pointermove", p.onMove, true);
      window.__flowPerf = p;
      const tick = (time) => {
        p.frames.push(time);
        if (!p.stop) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    })()`);
    const sx = targetInfo.sx;
    const sy = targetInfo.sy;
    await mouse("mouseMoved", sx, sy, { button: "none", buttons: 0 });
    await mouse("mousePressed", sx, sy, { button: "left", buttons: 1, clickCount: 1 });
    await new Promise((resolve) => setTimeout(resolve, 120));
    const steps = record ? 160 : 72;
    const dx = 120;
    const dy = 64;
    const nativeSamples = [];
    const dragStarted = performance.now();
    for (let i = 1; i <= steps; i += 1) {
      await mouse("mouseMoved", sx + (dx * i) / steps, sy + (dy * i) / steps, {
        button: "left",
        buttons: 1,
      });
      await new Promise((resolve) => setTimeout(resolve, 6));
      if (i === 24 || i === 48 || i === 66) {
        const sample = await cdp.evaluate(`(async () => {
          const sdk = await FlowSDK.create();
          return sdk.getPerformance();
        })()`);
        nativeSamples.push({ step: i, sample });
      }
    }
    const dragDispatchMs = performance.now() - dragStarted;
    const verifyLayer = process.env.FLOW_PERF_VERIFY_LAYER === "1" && targetInfo.zoom < 0.08;
    const staticRegion = async () => (await cdp.call("Page.captureScreenshot", {
      format: "png",
      clip: { x: 280, y: 300, width: 780, height: 350, scale: 1 },
    })).data;
    const held = verifyLayer ? await staticRegion() : null;
    await mouse("mouseReleased", sx + dx, sy + dy, { button: "left", buttons: 0, clickCount: 1 });
    await new Promise((resolve) => setTimeout(resolve, 200));
    if (verifyLayer && held !== (await staticRegion())) {
      throw new Error("拖动中和松手后的静态区域不一致");
    }

    const perf = await cdp.evaluate(`(() => {
      const p = window.__flowPerf;
      p.stop = true;
      window.removeEventListener("pointermove", p.onMove, true);
      const gaps = p.moves.slice(1).map((t, i) => t - p.moves[i]).sort((a, b) => a - b);
      const moveDuration = p.moves.at(-1) - p.moves[0];
      const frames = p.frames.slice();
      const intervals = [];
      for (let i = 1; i < frames.length; i += 1) intervals.push(frames[i] - frames[i - 1]);
      const sorted = intervals.slice().sort((a, b) => a - b);
      const avg = intervals.reduce((sum, value) => sum + value, 0) / (intervals.length || 1);
      const quantile = (q) => (sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * q))] : 0);
      return {
        pointer: {
          count: p.moves.length,
          hz: moveDuration > 0 ? 1000 * gaps.length / moveDuration : null,
          p95Ms: gaps[Math.floor(gaps.length * 0.95)] ?? null,
        },
        frames: frames.length,
        intervalCount: intervals.length,
        avgIntervalMs: avg,
        medianIntervalMs: quantile(0.5),
        p95IntervalMs: quantile(0.95),
        maxIntervalMs: sorted.at(-1) ?? 0,
        fps: 1000 / avg,
        over25ms: intervals.filter((value) => value > 25).length,
        over33ms: intervals.filter((value) => value > 33.4).length,
        over50ms: intervals.filter((value) => value > 50).length,
        sampleDurationMs: frames.length > 1 ? frames[frames.length - 1] - frames[0] : 0,
      };
    })()`);
    const after = await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      const g = sdk.getGraph();
      const n = g.nodes.find((entry) => entry.id === ${JSON.stringify(stress.first.id)}) ?? g.nodes[0];
      return { x: n.x, y: n.y, selection: g.selection, nodeCount: g.nodes.length, edgeCount: g.edges.length };
    })()`);
    const before = { x: targetInfo.x, y: targetInfo.y };
    const nativePerformance = await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      return sdk.getPerformance();
    })()`);
    console.log("INPUT", JSON.stringify({ ...perf.pointer, rafP95Ms: perf.p95IntervalMs }));
    console.log("native performance:", JSON.stringify(nativePerformance, null, 2));
    const result = {
      ...perf,
      nativePerformance,
      nativeSamples,
      dragDispatchMs,
      steps,
      target: { id: targetInfo.id, zoom: targetInfo.zoom, before, after, selected: after.selection.nodes },
      moved: Math.abs(after.x - before.x) > 1 || Math.abs(after.y - before.y) > 1,
      stress: { nodes: stress.nodes, edges: stress.edges, viewport: stress.viewport },
    };
    console.log("RESULT", JSON.stringify(result, null, 2));
    if (process.env.FLOW_PERF_SCREENSHOT) {
      for (let step = 0; step < 9; step += 1) {
        await mouse("mouseWheel", 568, 480, { deltaX: 0, deltaY: 160, modifiers: 2 });
        await new Promise((resolve) => setTimeout(resolve, 350));
      }
      await new Promise((resolve) => setTimeout(resolve, 1200));
      const zoom = await cdp.evaluate(`(async () => (await FlowSDK.create()).getGraph().viewport)()`);
      console.log("zoom screenshot viewport:", JSON.stringify(zoom));
      const zoomPerformance = await cdp.evaluate(`(async () => (await FlowSDK.create()).getPerformance())()`);
      console.log("zoom performance:", JSON.stringify(zoomPerformance));
      await capture(cdp, "stress-expanded-zoom");
    }
    if (!(nativePerformance.nodeDrag?.intervalCount > 0)) {
      throw new Error("没有采集到节点移动时的画布帧间隔");
    }
    if (verifyLayer) {
      const { frameWindow, wasmMemoryBytes, nodeDrag } = nativePerformance;
      const times = frameWindow.intervalsMs.slice().sort((a, b) => a - b);
      if (!times.length || times.length > 120 || times[0] <= 0 || times.at(-1) > 250 ||
          nodeDrag.intervalCount !== times.length || Math.abs(nodeDrag.fps - nativePerformance.fps) > 0.001 ||
          nodeDrag.p95IntervalMs !== times[Math.floor(times.length * 0.95)] ||
          !(wasmMemoryBytes > 0) || wasmMemoryBytes % 65536 !== 0 ||
          nodeDrag.reusedNodes !== 2559 || nodeDrag.reusedEdges !== 1883 || nodeDrag.nodeBatches !== 1) {
        throw new Error("帧间隔、WASM 容量或拖动末帧快照异常");
      }
      const panel = await cdp.evaluate(`(async () => {
        const root = document.getElementById("flow-performance");
        const value = key => root.querySelector('[data-field="' + key + '"]').textContent;
        const deadline = performance.now() + 2500;
        while (value("samples") !== "最近 ${times.length} 个间隔" && performance.now() < deadline) {
          await new Promise(resolve => setTimeout(resolve, 100));
        }
        return {
          visible: root.clientHeight > 0 && root.scrollWidth === root.clientWidth,
          wasm: value("wasm"), p95: value("p95"), reuse: value("dragReuse"),
          scrollable: root.scrollHeight > root.clientHeight && getComputedStyle(root).overflowY === "auto",
        };
      })()`);
      if (!panel.visible || !panel.scrollable || panel.wasm !== (wasmMemoryBytes / 1048576).toFixed(1) ||
          panel.p95 !== times[Math.floor(times.length * 0.95)].toFixed(2) || panel.reuse !== "2559 / 1883") {
        throw new Error("监测面板与 Rust 快照不符 " + JSON.stringify(panel));
      }
      const reused = nativeSamples.some(({ sample }) => sample.drawn.reusedEdges === 1883);
      const countsMatch = nativeSamples.every(({ sample }) =>
        sample.drawn.nodes === 2560 && sample.drawn.edges === 1884);
      const batched = nativeSamples.every(({ sample }) =>
        sample.drawn.reusedNodes === 2559 && sample.drawn.nodeBatches === 1);
      if (!reused || !countsMatch || !batched || nativePerformance.drawn.reusedEdges !== 0 ||
          nativePerformance.drawn.nodeBatches !== 0 || nativePerformance.drawn.reusedNodes !== 0) {
        throw new Error("拖动时的分块复用、绘制数量或松手后的缓存释放异常");
      }
    }
    if (!result.moved || !after.selection.nodes.includes(targetInfo.id)) {
      throw new Error("拖动没有命中预期节点");
    }
    const sync = nativePerformance.sceneSync;
    if (sync.nodesRebuilt !== 1 || sync.edgesRebuilt !== 2 || after.nodeCount !== 2560 || after.edgeCount !== 3768) {
      throw new Error("拖动后的图规模或增量重建数量异常");
    }
    if (record) await verifyRecording(cdp, profile);
    return result;
  } finally {
    cdp?.close();
    chrome.kill();
    server.close();
    try {
      fs.rmSync(profile, { recursive: true, force: true });
    } catch {}
  }
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

function writeResult(result) {
  if (process.env.FLOW_PERF_OUTPUT !== "-") {
    fs.writeFileSync(
      path.join(OUT_DIR, process.env.FLOW_PERF_OUTPUT ?? "stress-performance.json"),
      JSON.stringify(result, null, 2),
    );
  }
}

async function main() {
  const runs = Number(process.env.FLOW_PERF_RUNS ?? (transitions ? 4 : 1));
  if (!Number.isSafeInteger(runs) || runs < 1) throw new Error("FLOW_PERF_RUNS 应为正整数");
  const results = [];
  for (let i = 0; i < runs; i++) results.push(await runOnce(i));
  if (transitions) {
    const summary = summarizeTransitions(results);
    console.log("TRANSITIONS", JSON.stringify(summary));
    return writeResult({ summary, results });
  }
  if (switches) {
    const summary = summarizeSwitches(results.flat(), median);
    console.log("SWITCHES", JSON.stringify(summary));
    return writeResult({ summary, results });
  }
  if (runs === 1) return writeResult(results[0]);
  if (trace) {
    const metrics = ["fps", "p95Ms", "p95GapMs", "p95ZoomStepPercent", "p95PaintMs", "p95NodesMs", "firstDetailPaintMs",
      "refinementFrames", "refinementPaintMs", "longTasks", "textLines", "textEntries", "wasmBytes"];
    const summary = { runs };
    for (const key of metrics) {
      const samples = results.map(r => r[key]);
      summary[key] = samples.every(Number.isFinite) ? median(samples) : null;
    }
    console.log("MEDIANS", JSON.stringify(summary));
    return writeResult({ summary, results });
  }
  if (motion || process.env.FLOW_PERF_PROBE === "1") return writeResult(results);
  const drag = results.map((r) => r.nativePerformance.nodeDrag);
  const samples = results.flatMap((r) => r.nativeSamples.map(({ sample }) => sample));
  const summary = {
    runs,
    canvasFps: median(drag.map((d) => d.fps)),
    canvasP95Ms: median(drag.map((d) => d.p95IntervalMs)),
    rafFps: median(results.map((r) => r.fps)),
    rafP95Ms: median(results.map((r) => r.p95IntervalMs)),
    dragDispatchMs: median(results.map((r) => r.dragDispatchMs)),
    edgesMs: median(samples.map((s) => s.paintBreakdown.edgesMs)),
    edgeBuildMs: median(samples.map((s) => s.paintBreakdown.edgeBuildMs)),
    edgeSubmitMs: median(samples.map((s) => s.paintBreakdown.edgeSubmitMs)),
    reusedEdges: median(samples.map((s) => s.drawn.reusedEdges)),
  };
  console.log("MEDIANS", JSON.stringify(summary));
  writeResult({ summary, results });
}

main().catch((error) => {
  console.error(error.stack ?? error);
  process.exitCode = 1;
});
