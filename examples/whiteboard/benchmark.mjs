import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { dependency, home } from "./paths.mjs";

const { chromium } = dependency("playwright-core");
const rounds = Number(process.env.ROUNDS || 5);
const url = process.env.BOARD_URL || "http://127.0.0.1:8091/";
const executablePath = process.env.CHROME || "C:/Program Files/Google/Chrome/Application/chrome.exe";
const launch = () =>
  chromium.launch({
    executablePath,
    headless: true,
    args: [
      "--enable-unsafe-webgpu",
      "--disable-frame-rate-limit",
      "--disable-background-timer-throttling",
    ],
  });
const result = { viewport: { width: 1440, height: 900 }, rounds: [] };
const quantile = (values, q) => values.slice().sort((a, b) => a - b)[Math.ceil(values.length * q) - 1];
const median = (values) => quantile(values, 0.5);

async function run(mode, browser) {
  result.browser = browser.version();
  const page = await browser.newPage({ viewport: result.viewport, deviceScaleFactor: 1 });
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(msg.text());
  });
  // 两个包都在静态画布重置坐标系时计时，剔除仅光标、选区和面板更新。
  await page.addInitScript(() => {
    window.staticFrames = [];
    const original = CanvasRenderingContext2D.prototype.setTransform;
    CanvasRenderingContext2D.prototype.setTransform = function (...args) {
      if (
        this.canvas.classList.contains("static") &&
        args.length === 6 &&
        args[0] === 1 &&
        args[3] === 1
      ) {
        window.staticFrames.push(performance.now());
      }
      return original.apply(this, args);
    };
  });
  await page.goto(url + "?bench=1&backend=" + mode);
  await page.waitForFunction(
    () => window.whiteboard?.ready && whiteboard.api.getSceneElements().length === 1200,
  );
  const startup = await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    return performance.now();
  });
  await page.waitForTimeout(600);
  if (!result.gpu && mode === "flow")
    result.gpu = await page.evaluate(async () => {
      const info = (await navigator.gpu.requestAdapter())?.info;
      return info && [info.vendor, info.architecture, info.description].join(" ");
    });
  const info = await page.evaluate(async (mode) => {
    const { api } = window.whiteboard;
    if (whiteboard.mode !== mode) throw Error("渲染器不匹配 " + whiteboard.mode);
    const canvas = document.querySelector("canvas.interactive");
    const raf = () => new Promise((resolve) => requestAnimationFrame(resolve));
    const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const camera = () => {
      const s = api.getAppState();
      return [s.scrollX, s.scrollY, s.zoom.value];
    };
    const dispatch = (type, x, y) =>
      canvas.dispatchEvent(
        new PointerEvent(type, {
          clientX: x,
          clientY: y,
          button: 0,
          buttons: type === "pointerup" ? 0 : 1,
          pointerType: "mouse",
          pointerId: 1,
          isPrimary: true,
          bubbles: true,
          cancelable: true,
        }),
      );
    const stats = () => window.__flow?.stats;
    const measure = async (type, count) => {
      const isWheel = type === "zoom";
      const isPan = type === "pan";
      api.setActiveTool({ type: isPan ? "hand" : "selection" });
      api.updateScene({
        appState: { scrollX: 0, scrollY: 0, zoom: { value: 1 }, selectedElementIds: {} },
      });
      await pause(220);
      const node = api.getSceneElements()[619];
      const originX = isPan ? 730 : node.x + node.width / 2;
      const originY = isPan ? 420 : node.y + node.height / 2 + canvas.getBoundingClientRect().top;
      const before = [node.x, node.y];
      if (!isWheel) dispatch("pointerdown", originX, originY);
      const move = (i) => {
        if (isWheel) {
          const direction = i % 12 < 6 ? -1 : 1;
          canvas.dispatchEvent(
            new WheelEvent("wheel", {
              clientX: 720,
              clientY: 460,
              ctrlKey: true,
              deltaY: direction * 4,
              bubbles: true,
              cancelable: true,
            }),
          );
        } else {
          dispatch(
            "pointermove",
            originX + Math.round(30 * Math.sin(i * 0.13)),
            originY + Math.round(17 * Math.sin(i * 0.23)),
          );
        }
      };
      const warmup = isWheel ? 12 : 20;
      for (let i = 0; i < warmup; i++) {
        await raf();
        move(i);
      }
      await raf();
      const times = window.staticFrames;
      times.length = 0;
      const startStats = { ...stats() };
      const zooms = [],
        shifts = [],
        moves = [];
      let uploads = 0,
        geometry = 0,
        lastFrame = startStats.frames;
      for (let i = warmup; i < warmup + count; i++) {
        move(i);
        await raf();
        const [x, , zoom] = camera();
        zooms.push(zoom);
        shifts.push(x);
        moves.push(api.getSceneElements()[619].x);
        if (stats() && lastFrame !== stats().frames) {
          lastFrame = stats().frames;
          uploads += stats().uploads;
          geometry += stats().instanceBytes;
        }
      }
      const intervals = times.slice(1).map((t, i) => t - times[i]);
      const current = { ...stats() };
      if (!isWheel) dispatch("pointerup", originX, originY);
      let settle = 0;
      if (isWheel) {
        const start = performance.now();
        let last = start;
        do {
          await raf();
          const now = performance.now();
          settle = Math.max(settle, now - last);
          last = now;
        } while (last - start < 720);
        if (api.getAppState().shouldCacheIgnoreZoom || stats()?.fallbacks)
          throw Error("缩放结束未恢复精细绘制");
      } else await pause(150);
      const span = (a) => Math.max(...a) - Math.min(...a);
      const change = [span(shifts), span(zooms), span(moves)];
      if (change[isWheel ? 1 : isPan ? 0 : 2] <= 0 || intervals.length < count * 0.8) {
        throw Error(
          type + " 操作未生效 " + JSON.stringify({ before, change, frames: intervals.length, current }),
        );
      }
      if (
        mode === "flow" &&
        (current.fallbacks || !current.sprites || current.frames - startStats.frames < count * 0.8)
      ) {
        throw Error(type + " 未使用 GPU " + JSON.stringify(current));
      }
      return {
        intervals,
        change,
        settle,
        uploads,
        geometry,
        sprites: current.sprites,
        fallbacks: current.fallbacks,
      };
    };
    return {
      pan: await measure("pan", 120),
      drag: await measure("drag", 120),
      zoom: await measure("zoom", 78),
    };
  }, mode);
  if (errors.length) throw Error(errors.slice(0, 3).join("\n"));
  for (const data of Object.values(info)) {
    const v = data.intervals;
    data.fps = (1000 * v.length) / v.reduce((a, b) => a + b, 0);
    data.p95 = quantile(v, 0.95);
    data.max = Math.max(...v);
    data.slow = v.filter((t) => t > 16.67).length;
  }
  await page.close();
  return { ...info, startup };
}
async function main() {
  for (let i = 0; i < rounds; i++) {
    const pair = {};
    for (const mode of i % 2 ? ["flow", "original"] : ["original", "flow"]) {
      const browser = await launch();
      try {
        pair[mode] = await run(mode, browser);
      } finally {
        await browser.close();
      }
      console.log(
        i + 1,
        mode,
        pair[mode].startup,
        pair[mode].zoom.settle,
        Object.values(pair[mode])
          .filter((v) => v.intervals)
          .map((v) => [v.fps.toFixed(1), v.p95.toFixed(2), v.intervals.length, v.change, v.uploads]),
      );
    }
    result.rounds.push(pair);
    await writeFile(join(home, "results.json"), JSON.stringify(result, null, 2));
  }
  const summary = {
    startup: Object.fromEntries(
      ["original", "flow"].map((m) => [m, median(result.rounds.map((r) => r[m].startup))]),
    ),
  };
  for (const action of ["pan", "drag", "zoom"]) {
    summary[action] = {};
    for (const mode of ["original", "flow"]) {
      const samples = result.rounds.map((r) => r[mode][action]);
      const metric = (key) => +median(samples.map((r) => r[key])).toFixed(2);
      summary[action][mode] = {
        fps: metric("fps"),
        p95: metric("p95"),
        max: metric("max"),
        slow: metric("slow"),
        uploads: metric("uploads"),
        geometry: metric("geometry"),
        settle: metric("settle"),
      };
    }
  }
  console.log(JSON.stringify({ browser: result.browser, gpu: result.gpu, summary }, null, 2));
}
await main();
