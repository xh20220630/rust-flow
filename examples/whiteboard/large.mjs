import { dependency, home } from "./paths.mjs";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";

const { chromium } = dependency("playwright-core");
// 全景下原版为每个节点建立独立的画布缓存。大图可能需要较长时间。
const counts = (process.env.COUNTS || "10000,50000,100000").split(",").map(Number);
const modes = (process.env.MODES || "flow,original").split(",");
const views = (process.env.VIEWS || "overview,detail").split(",");
const out = [];
const rounds = Number(process.env.ROUNDS || 1);
async function test(count, mode, view) {
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROME || "C:/Program Files/Google/Chrome/Application/chrome.exe",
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
    const url = process.env.BOARD_URL || "http://127.0.0.1:8091/";
    await page.goto(url + "?bench=1&count=" + count + "&view=" + view + "&backend=" + mode, {
      timeout: 90000,
    });
    await page.waitForFunction(() => window.whiteboard?.ready && whiteboard.run, null, {
      timeout: 90000,
    });
    await page.waitForTimeout(380);
    const initial = await page.evaluate(() => {
      const api = whiteboard.api;
      return {
        ready: Math.round(whiteboard.readyMs),
        count: api.getSceneElements().length,
        mode: whiteboard.mode,
        zoom: api.getAppState().zoom.value,
        stats: window.__flow?.stats,
      };
    });
    console.log(count, mode, view, "ready", initial.ready, initial.zoom, initial.stats?.sprites);
    if (
      initial.count !== count ||
      initial.mode !== mode ||
      initial.stats?.fallbacks ||
      (mode === "flow" && view === "overview" && initial.stats.sprites !== count)
    )
      throw Error(JSON.stringify(initial));
    const result = await page.evaluate(() => whiteboard.run());
    if (errors.length) throw Error(errors.slice(0, 2).join(" "));
    return { initial, ...result };
  } finally {
    await browser.close();
  }
}
for (let i = 0; i < rounds; i++)
  for (const count of counts)
    for (const view of views)
      for (const mode of i % 2 ? [...modes].reverse() : modes) {
        try {
          const r = await test(count, mode, view);
          console.log(count, mode, view, ...["pan", "drag", "zoom"].map((k) => [r[k].fps, r[k].p95]));
          out.push(r);
        } catch (error) {
          console.error(count, mode, view, error.message.slice(0, 510));
          out.push({ count, mode, view, error: error.message });
          process.exitCode = 1;
        }
        await writeFile(
          join(home, process.env.RESULT_FILE || "results-large.json"),
          JSON.stringify(out, null, 2),
        );
      }
