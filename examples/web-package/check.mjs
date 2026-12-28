import assert from "node:assert/strict";
import { chromium } from "playwright-core";
import { createServer } from "vite";

const server = await createServer({
  server: { host: "127.0.0.1", port: 0 },
  plugins: [
    {
      name: "test-flow-api",
      transformIndexHtml: {
        order: "pre",
        handler: (html) =>
          html.replace(
            "</body>",
            '<script type="module">import { createFlow } from "rust-canvas-engine"; window.mountFlow=createFlow;</script></body>',
          ),
      },
    },
  ],
});
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ channel: "chrome", headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  await page.goto(server.resolvedUrls.local[0]);
  const canvas = page.locator("#flow canvas");
  await canvas.waitFor();
  const backend = await canvas.getAttribute("data-renderer");
  const b = await canvas.boundingBox();
  const x = b.x + 120,
    y = b.y + b.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 60, y - 60, { steps: 8 });
  await page.mouse.up();
  assert.match(await page.locator("#status").innerText(), /收到工单 已移动到/);
  const initial = await page.locator("#zoom").innerText();
  await page.mouse.wheel(0, -120);
  await page.waitForFunction(
    (initial) => document.querySelector("#zoom").textContent !== initial,
    initial,
  );
  await page.selectOption("#backend", "canvas2d");
  await page.waitForSelector('#flow canvas[data-renderer="canvas2d"]');
  assert.equal(await canvas.count(), 1);
  const checks = await page.evaluate(async () => {
    const frame = () => new Promise((resolve) => requestAnimationFrame(resolve));
    const host = document.createElement("div");
    host.style.cssText = "position:fixed;top:0;left:0;width:560px;height:300px";
    document.body.append(host);
    const graph = {
      nodes: [
        { id: 1, title: "start", kind: "trigger", position: { x: 0, y: 0 } },
        { id: "1", title: "end", kind: "output", position: { x: 340, y: 0 } },
      ],
      edges: [{ source: 1, target: "1" }],
    };
    const instance = await window.mountFlow(host, { ...graph, renderer: "canvas2d" });
    await frame();
    const pixels = instance.canvas.getContext("2d").getImageData(0, 0, 560, 300).data;
    const colors = new Set(new Uint32Array(pixels.buffer)).size;
    instance.moveNode(1, { x: 10, y: 30 });
    const detached = instance.getGraph();
    detached.nodes[0].position.x = 77;
    const isolated = instance.getGraph().nodes[0].position.x === 10 && graph.nodes[0].position.x === 0;
    let rejected = false;
    try {
      instance.setGraph({ ...graph, edges: [{ source: "1", target: 1 }] });
    } catch {
      rejected = instance.getGraph().nodes[0].position.x === 10;
    }
    instance.setViewport({ x: 12, y: 10, zoom: 1 });
    instance.panBy(10, 20);
    instance.zoomBy(2, { x: 22, y: 30 });
    const view = instance.getViewport();
    instance.setGraph({ nodes: [] }, { fitView: false });
    await frame();
    const empty = instance.getGraph().nodes.length === 0 && instance.getViewport().zoom === 2;
    host.style.width = "460px";
    await frame();
    await frame();
    const resized = instance.canvas.width === 460;
    instance.destroy();
    instance.destroy();
    const controller = new AbortController();
    await window.mountFlow(host, { ...graph, signal: controller.signal, renderer: "canvas2d" });
    controller.abort();
    return {
      painted: colors > 20,
      isolated,
      rejected,
      empty,
      resized,
      view,
      removed: host.children.length === 0,
      independent: document.querySelectorAll("#flow canvas").length === 1,
    };
  });
  assert.deepEqual(checks, {
    painted: true,
    isolated: true,
    rejected: true,
    empty: true,
    resized: true,
    view: { x: 22, y: 30, zoom: 2 },
    removed: true,
    independent: true,
  });
  await page.addInitScript(() => Object.defineProperty(navigator, "gpu", { value: undefined }));
  await page.reload();
  await page.waitForSelector('#flow canvas[data-renderer="canvas2d"]');
  assert.deepEqual(errors, []);
  console.log({ backend, autoFallback: true, ...checks });
} finally {
  await browser?.close();
  await server.close();
}
