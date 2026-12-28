import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dependency } from "./paths.mjs";
const { chromium } = dependency("playwright-core");
const browser = await chromium.launch({
  executablePath: process.env.CHROME || "C:/Program Files/Google/Chrome/Application/chrome.exe",
  headless: true,
  args: ["--enable-unsafe-webgpu"],
});
const url = process.env.BOARD_URL || "http://127.0.0.1:8091/";
const errors = [];
const viewport = { width: 1440, height: 900 };
const ready = async (page) => {
  await page.waitForFunction(() => window.whiteboard?.ready);
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(480);
};
async function open(query, scale = 1) {
  const page = await browser.newPage({ viewport, deviceScaleFactor: scale });
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(msg.text());
  });
  await page.addInitScript(() => {
    delete window.showSaveFilePicker;
    delete window.showOpenFilePicker;
  });
  await page.goto(url + query);
  await ready(page);
  assert.equal(
    await page.evaluate(() => whiteboard.mode),
    query.includes("original") ? "original" : "flow",
  );
  return page;
}

async function drawing() {
  const page = await open("?blank=1");
  const types = () => page.evaluate(() => whiteboard.api.getSceneElements().map((e) => e.type));
  for (const [i, key] of ["r", "d", "o", "a", "l", "p"].entries()) {
    const x = 360 + (i % 3) * 270,
      y = 200 + Math.floor(i / 3) * 230;
    await page.keyboard.press(key);
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 160, y + 100, { steps: 9 });
    await page.mouse.up();
    await page.keyboard.press("Escape");
  }
  await page.keyboard.press("t");
  await page.mouse.click(540, 640);
  await page.keyboard.insertText("测试 Flow 0123");
  await page.keyboard.press("Escape");
  await page.waitForTimeout(200);
  const expected = ["rectangle", "diamond", "ellipse", "arrow", "line", "freedraw", "text"];
  assert.deepEqual(await types(), expected);
  await page.keyboard.press("Control+z");
  await page.waitForTimeout(120);
  assert.deepEqual(await types(), expected.slice(0, -1));
  await page.keyboard.press("Control+Shift+z");
  await page.waitForTimeout(160);
  assert.deepEqual(await types(), expected);
  await page.click("#original");
  await ready(page);
  assert.deepEqual(await types(), expected);
  assert.equal(await page.evaluate(() => whiteboard.mode), "original");
  await page.click("#flow");
  await ready(page);
  assert.deepEqual(await types(), expected);
  assert.equal(await page.evaluate(() => __flow.stats.sprites), expected.length);
  const [file] = await Promise.all([
    page.waitForEvent("download", { timeout: 5000 }),
    page.keyboard.press("Control+s"),
  ]);
  const saved = JSON.parse(await readFile(await file.path(), "utf8"));
  assert.equal(saved.type, "excalidraw");
  assert.deepEqual(
    saved.elements.map((e) => e.type),
    expected,
  );
  await page.keyboard.press("e");
  await page.mouse.move(440, 165);
  await page.mouse.down();
  await page.mouse.move(440, 235, { steps: 15 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  assert.deepEqual(await types(), expected.slice(1));
  await page.keyboard.press("Escape");
  await page.evaluate((saved) => {
    const dt = new DataTransfer();
    dt.items.add(
      new File([JSON.stringify(saved)], "roundtrip.excalidraw", {
        type: "application/vnd.excalidraw+json",
      }),
    );
    document.querySelector("canvas.interactive").dispatchEvent(
      new DragEvent("drop", {
        bubbles: true,
        cancelable: true,
        clientX: 630,
        clientY: 351,
        dataTransfer: dt,
      }),
    );
  }, saved);
  await page.waitForTimeout(600);
  assert.deepEqual(await types(), expected);
  await page.close();
  console.log("绘图、文本、撤销重做、跨后端草稿、文件导出和重新导入、橡皮通过");
}

async function fixture(page) {
  await page.evaluate(async () => {
    const api = whiteboard.api;
    const shapes = api.getSceneElements();
    const rect = shapes.find((e) => e.type === "rectangle");
    const icon = document.createElement("canvas");
    icon.width = 128;
    icon.height = 96;
    const ctx = icon.getContext("2d");
    ctx.fillStyle = "#ffa94d";
    ctx.fillRect(0, 0, 128, 96);
    ctx.fillStyle = "#5f3dc4";
    ctx.fillRect(0, 0, 42, 66);
    api.addFiles([{ id: "testimg", mimeType: "image/png", dataURL: icon.toDataURL(), created: 1 }]);
    const data = [
      {
        ...rect,
        type: "frame",
        id: "frame1",
        name: "Frame 1",
        x: 380,
        y: 200,
        width: 300,
        height: 230,
        roundness: null,
      },
      {
        ...rect,
        id: "clipped",
        angle: 0.34,
        frameId: "frame1",
        x: 340,
        y: 240,
        width: 270,
        height: 220,
      },
      {
        ...rect,
        id: "red",
        x: 730,
        y: 220,
        width: 190,
        height: 190,
        angle: -0.28,
        backgroundColor: "#ef4444",
        fillStyle: "solid",
      },
      {
        ...rect,
        id: "blue",
        x: 796,
        y: 266,
        width: 175,
        height: 148,
        backgroundColor: "#3b82f6",
        fillStyle: "solid",
        opacity: 45,
        angle: 0.43,
      },
      {
        ...rect,
        id: "image1",
        type: "image",
        fileId: "testimg",
        status: "saved",
        scale: [-1, 1],
        crop: null,
        x: 551,
        y: 502,
        width: 224,
        height: 168,
        angle: -0.22,
      },
    ].map((el, i) => ({ ...el, index: null, version: 7 + i }));
    api.updateScene({ elements: data, appState: { scrollX: 0, scrollY: 0, zoom: { value: 1 } } });
  });
  await page.waitForTimeout(750);
}

async function compare(a, b, name, clip = { x: 240, y: 158, width: 900, height: 620 }) {
  const shots = await Promise.all(
    [a, b].map(async (page) => (await page.screenshot({ clip })).toString("base64")),
  );
  const result = await a.evaluate(async (shots) => {
    const [left, right] = await Promise.all(
      shots.map(async (data) => {
        const img = await createImageBitmap(await (await fetch("data:image/png;base64," + data)).blob());
        const canvas = document.createElement("canvas");
        canvas.width = img.width;
        canvas.height = img.height;
        const ctx = canvas.getContext("2d");
        ctx.drawImage(img, 0, 0);
        return ctx.getImageData(0, 0, img.width, img.height).data;
      }),
    );
    let ink = 0,
      delta = 0,
      total = 0;
    for (let i = 0; i < left.length; i += 4) {
      if (Math.min(left[i], left[i + 1], left[i + 2], right[i], right[i + 1], right[i + 2]) < 240) ink++;
      const diff = Math.max(...[0, 1, 2].map((c) => Math.abs(left[i + c] - right[i + c])));
      if (diff > 24) delta++;
      total += diff;
    }
    return { ink, delta, mean: (total * 4) / left.length };
  }, shots);
  console.log(name, result);
  assert.ok(
    result.ink > 5000 && result.mean < 3 && result.delta / result.ink < 0.1,
    name + " 画面对比失败",
  );
  assert.equal(await a.evaluate(() => __flow.stats.fallbacks), 0);
}
async function lateDevice(fail) {
  const page = await browser.newPage({ viewport });
  await page.addInitScript((fail) => {
    const create = GPUAdapter.prototype.requestDevice;
    GPUAdapter.prototype.requestDevice = async function (...args) {
      await new Promise((resolve) => setTimeout(resolve, 550));
      if (fail) throw Error("test device unavailable");
      return create.apply(this, args);
    };
  }, fail);
  await page.goto(url + "?bench=1");
  await ready(page);
  assert.equal(await page.evaluate(() => whiteboard.mode), fail ? "fallback" : "flow");
  assert.equal(await page.evaluate(() => whiteboard.api.getSceneElements().length), 1200);
  if (fail) {
    assert.ok(
      await page.evaluate(() => {
        const data = document
          .querySelector("canvas.static")
          .getContext("2d")
          .getImageData(0, 0, 1250, 650).data;
        return data.some((byte, i) => i % 4 === 0 && byte < 140);
      }),
    );
  } else {
    assert.equal(await page.evaluate(() => __flow.stats.sprites), 1200);
    assert.ok(await page.evaluate(() => __flow.stats.capacity <= 16 * 1024 * 1024));
  }
  await page.close();
}

try {
  await lateDevice(false);
  await lateDevice(true);
  console.log("延迟设备、初始化失败回退、按需图集通过");
  await drawing();
  for (const dpr of [1, 2]) {
    const a = await open("?bench=1", dpr),
      b = await open("?backend=original&bench=1", dpr);
    await compare(a, b, "1200 个元素 DPR " + dpr);
    for (const page of [a, b]) await fixture(page);
    await compare(a, b, "旋转、裁剪、透明叠放、翻转图片 DPR " + dpr);
    for (const page of [a, b])
      await page.evaluate(() =>
        whiteboard.api.updateScene({
          appState: { theme: "dark", zoom: { value: 0.83 }, scrollX: 43.5 },
        }),
      );
    await a.waitForTimeout(500);
    await compare(a, b, "深色模式和非整数缩放 DPR " + dpr);
    if (dpr === 1) {
      await a.evaluate(() => {
        const api = whiteboard.api;
        const rect = api.getSceneElements().find((e) => e.type === "rectangle");
        api.updateScene({
          elements: [{ ...rect, id: "big", x: 0, y: 0, width: 3400, frameId: null, angle: 0 }],
          appState: { zoom: { value: 1 } },
        });
      });
      await a.waitForFunction(() => whiteboard.mode === "fallback", null, { timeout: 3000 });
      assert.ok(
        await a.evaluate(
          () => document.querySelector(".flow-surface").hidden && __flow.stats.fallbacks > 0,
        ),
      );
      await a.evaluate(() => whiteboard.api.updateScene({ elements: [] }));
      await a.waitForFunction(() => whiteboard.mode === "flow" && __flow.stats.sprites === 0, null, {
        timeout: 3000,
      });
      console.log("超大图形回退与 WebGPU 恢复通过");
    }
    await a.close();
    await b.close();
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
