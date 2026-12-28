import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { chromium } from "playwright-core";
import { createServer } from "vite";
import { RustCanvas as ReactCanvas } from "rust-canvas-engine-react";
import { RustCanvas as VueCanvas } from "rust-canvas-engine-vue";

assert.ok(ReactCanvas && VueCanvas);
const html = readFileSync("dist/index.html", "utf8");
const file = html.match(/<script type="module" crossorigin src="\.\/(assets\/[^"]+\.js)"><\/script>/);
assert.ok(file);
const js = readFileSync("dist/" + file[1], "utf8");
assert.equal(js.split("AGFzbQE").length - 1, 1, "expected one embedded WASM runtime");
writeFileSync(
  "dist/demo.html",
  html.replace(
    file[0],
    () => '<script type="module">' + js.replaceAll("</script", "<\\/script") + "</script>",
  ),
);

const browser = await chromium.launch({ channel: "chrome", headless: true });
let server;
try {
  const page = await browser.newPage({ viewport: { width: 1200, height: 1050 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  await page.goto(pathToFileURL("dist/demo.html").href);
  for (const name of ["react", "vue"]) {
    const panel = page.locator("#" + name);
    const canvas = panel.locator("canvas");
    await panel.getByText(/就绪/).waitFor();
    assert.equal(await canvas.count(), 1);
    const b = await canvas.boundingBox();
    assert.ok(b.width > 800 && b.height > 240);
    const z = Math.min((b.width - 72) / 834, (b.height - 72) / 236);
    const x = b.x + b.width / 2 - 305 * z,
      y = b.y + b.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 35, y - 32, { steps: 6 });
    await page.mouse.up();
    await panel.getByText(/已移动 in/).waitFor({ timeout: 4000 });
    await panel.getByRole("button", { name: "添加回访" }).click();
    await panel.getByText("5 个节点 · 4 条连线").waitFor({ timeout: 4000 });
    const other = page.locator(name === "react" ? "#vue" : "#react");
    assert.match(await other.innerText(), /4 个节点 · 3 条连线/);
    await panel.getByRole("button", { name: "移除回访" }).click();
    await panel.getByText("4 个节点 · 3 条连线").waitFor();
    await panel.locator("select").selectOption("canvas2d");
    await panel.locator('canvas[data-renderer="canvas2d"]').waitFor();
    assert.equal(await canvas.count(), 1);
    console.log(name, "drag, edge changes, isolation and renderer switch passed");
  }
  server = await createServer({ server: { host: "127.0.0.1", port: 0 } });
  await server.listen();
  await page.goto(server.resolvedUrls.local[0]);
  await page.locator("#react canvas").waitFor();
  await page.locator("#vue canvas").waitFor();
  const result = await page.evaluate(async () => {
    const { unmount } = await import("/main.tsx");
    unmount();
    const leftover = document.querySelectorAll("canvas").length;
    const { createFlow } = await import("/node_modules/rust-canvas-engine/index.js");
    const container = document.createElement("div");
    container.style.cssText = "height:400px;width:800px";
    document.body.append(container);
    const events = [];
    const flow = await createFlow({
      container,
      renderer: "canvas2d",
      onNodesChange: (nodes) => events.push("n" + nodes.length),
      onEdgesChange: (edges) => events.push("e" + edges.length),
    });
    flow.addNode({ id: "a", position: { x: 100, y: 100 }, data: { label: "Hello Rust Canvas" } });
    flow.addNode({ id: "b", position: { x: 400, y: 100 }, title: "完成" });
    flow.addEdge({ id: "go", source: "a", target: "b" });
    flow.fitView();
    const initial = flow.getGraph();
    let rejected = false;
    try {
      flow.addEdge({ source: "missing", target: "a" });
    } catch {
      rejected = true;
    }
    const edges = flow.getGraph().edges.length;
    flow.removeEdge("go");
    flow.removeNode("b");
    flow.destroy();
    const legacy = await createFlow(container, { renderer: "canvas2d" });
    legacy.destroy();
    return {
      leftover,
      edges,
      rejected,
      events,
      label: initial.nodes[0].data.label,
      remaining: container.childElementCount,
    };
  });
  assert.deepEqual(result, {
    leftover: 0,
    edges: 1,
    rejected: true,
    events: ["n1", "n2", "e1", "e0", "n1"],
    label: "Hello Rust Canvas",
    remaining: 0,
  });
  assert.deepEqual(errors, []);
  console.log("StrictMode, unmount, object and legacy API, failure rollback passed");
} finally {
  await server?.close();
  await browser.close();
}
