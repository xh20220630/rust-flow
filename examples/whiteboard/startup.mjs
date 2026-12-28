import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { dependency, home } from "./paths.mjs";
const { chromium } = dependency("playwright-core");
const urls = [process.env.BASELINE_URL, process.env.BOARD_URL || "http://127.0.0.1:8091/"].filter(
  Boolean,
);
const rounds = Number(process.env.ROUNDS || 5);
const results = [];
async function measure(url) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME || "C:/Program Files/Google/Chrome/Application/chrome.exe",
    headless: true,
    args: [
      "--enable-unsafe-webgpu",
      "--disable-frame-rate-limit",
      "--disable-background-timer-throttling",
    ],
  });
  try {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(m.text());
    });
    await page.addInitScript(() => {
      const timings = (window.startupProbe = { atlas: 0, atlasMs: 0 });
      const clock = () => performance.now();
      function measureAsync(target, method, name) {
        const original = target[method];
        target[method] = function (...args) {
          const t = clock();
          return original.apply(this, args).then((value) => {
            timings[name] = clock() - t;
            timings[name + "At"] = t;
            return value;
          });
        };
      }
      measureAsync(WebAssembly, "instantiateStreaming", "compile");
      measureAsync(GPU.prototype, "requestAdapter", "adapter");
      measureAsync(GPUAdapter.prototype, "requestDevice", "device");
      const create = GPUDevice.prototype.createTexture;
      GPUDevice.prototype.createTexture = function (desc) {
        const t = clock();
        const texture = create.apply(this, arguments);
        if (desc.label === "Flow whiteboard sprites") {
          timings.atlas = (texture.width * texture.height * texture.depthOrArrayLayers * 4) / 1048576;
          timings.atlasMs += clock() - t;
        }
        return texture;
      };
      let drawing = false;
      const acquire = GPUCanvasContext.prototype.getCurrentTexture;
      GPUCanvasContext.prototype.getCurrentTexture = function (...args) {
        const frame = acquire.apply(this, args);
        drawing = true;
        return frame;
      };
      let sprites = 0;
      const draw = GPURenderPassEncoder.prototype.draw;
      GPURenderPassEncoder.prototype.draw = function (vertices, instances, ...args) {
        if (drawing && vertices === 6) sprites = instances;
        return draw.call(this, vertices, instances, ...args);
      };
      const submit = GPUQueue.prototype.submit;
      GPUQueue.prototype.submit = function (...args) {
        const out = submit.apply(this, args);
        if (drawing && !timings.firstSubmit && window.__flow?.stats.frames)
          timings.firstSubmit = clock();
        if (sprites === 1200 && !timings.firstContent) timings.firstContent = clock();
        return out;
      };
    });
    const data = [];
    for (const cache of ["cold", "warm"]) {
      await page.goto(url + "?bench=1");
      await page.waitForFunction(
        () => window.whiteboard?.ready && whiteboard.api.getSceneElements().length === 1200,
      );
      const result = await page.evaluate(async () => {
        await document.fonts.ready;
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        const ready = performance.now();
        const resources = performance.getEntriesByType("resource");
        const wasm = resources.find((e) => e.name.endsWith(".wasm"));
        const stats = window.__flow?.stats;
        if (
          whiteboard.mode !== "flow" ||
          !stats?.sprites ||
          stats.fallbacks ||
          !wasm ||
          !startupProbe.firstContent
        )
          throw Error("首帧缺失或渲染回退");
        return {
          ...startupProbe,
          ready,
          wasmAt: wasm.startTime,
          wasmMs: wasm.duration,
          bytes: wasm.transferSize,
          raw: wasm.decodedBodySize,
          sprites: stats.sprites,
        };
      });
      data.push({ url, cache, ...result });
    }
    if (errors.length) throw Error(errors[0]);
    return data;
  } finally {
    await browser.close();
  }
}
for (let i = 0; i < rounds; i++) {
  for (const url of i % 2 ? [...urls].reverse() : urls) {
    const values = await measure(url);
    results.push(...values);
    console.log(
      i + 1,
      url,
      values.map((v) => Math.round(v.ready)),
    );
  }
}
await writeFile(join(home, "results-startup.json"), JSON.stringify(results, null, 2));
for (const url of urls)
  for (const cache of ["cold", "warm"]) {
    const samples = results.filter((r) => r.url === url && r.cache === cache);
    const median = (key) =>
      samples.map((v) => v[key]).sort((a, b) => a - b)[Math.floor(samples.length / 2)];
    console.log(
      url,
      cache,
      JSON.stringify(
        Object.fromEntries(
          Object.keys(samples[0])
            .filter((k) => typeof samples[0][k] === "number")
            .map((k) => [k, +median(k).toFixed(2)]),
        ),
      ),
    );
  }
