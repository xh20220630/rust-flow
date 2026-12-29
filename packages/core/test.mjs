import { test } from "node:test";
import assert from "node:assert/strict";
import { createFlow } from "./index.js";

test("import is safe without a browser or an initialized engine", async () => {
  assert.equal(typeof createFlow, "function");
  await assert.rejects(createFlow(null), /container/);
});

test("object options accept data.label and still validate the graph before loading WASM", async () => {
  const container = { nodeType: 1, ownerDocument: {} };
  const card = { id: "hello", data: { label: "Hello" }, position: { x: 1, y: 2 } };
  await assert.rejects(createFlow({ container, nodes: [card, card] }), /duplicate node/);
  await assert.rejects(createFlow({ container, nodes: [{ ...card, data: {} }] }), /data.label/);
  await assert.rejects(createFlow({ container, signal: AbortSignal.abort() }), { name: "AbortError" });
});

test("invalid input and cancelled mounts fail before loading WASM", async () => {
  const host = { nodeType: 1, ownerDocument: {} };
  const card = { id: "a", title: "审批", position: { x: 1, y: 2 } };
  await assert.rejects(createFlow(host, { nodes: [card, card] }), /duplicate node/);
  await assert.rejects(
    createFlow(host, { nodes: [card], edges: [{ source: "a", target: 12 }] }),
    /endpoint/,
  );
  await assert.rejects(
    createFlow(host, { nodes: [{ ...card, position: { x: Infinity, y: 0 } }] }),
    /Invalid x/,
  );
  await assert.rejects(createFlow(host, { signal: AbortSignal.abort() }), { name: "AbortError" });
});

test("自定义场景保留实例编号，移动不重复上传图集，取消时释放资源", async () => {
  const { bindScene } = await import("./scene.js");
  const calls = [], uploads = [];
  // 在 Node 中只验证桥接协议。canvas 模拟离屏图集，无需浏览器设备或操作系统字体。
  const doc = {
    createElement() {
      return {
        getContext() {
          return {
            canvas: this,
            // 使用与浏览器相同的 RGBA 字节长度，覆盖分级、分块上传的边界。
            getImageData: (_x, _y, w, h) => ({ data: new Uint8ClampedArray(w * h * 4) }),
            save() {}, restore() {}, translate() {}, scale() {},
            beginPath() {}, rect() {}, clip() {}, clearRect() {}, drawImage() {},
          };
        },
      };
    },
  };
  const canvas = { ownerDocument: doc, dataset: {} };
  const device = {
    sprite(layer, id) { calls.push(["put", layer, id]); },
    remove(layer, id) { calls.push(["remove", layer, id]); },
    upload(data, page, level, top, bottom) {
      assert.ok(bottom > top && bottom - top <= 256);
      assert.equal(data.byteLength, (2048 >> level) * 4 * (bottom - top));
      uploads.push([page, level, top, bottom]);
    },
    draw() { return 0; },
    instances() { return 1; },
    free() { calls.push(["free"]); },
  };
  const controller = new AbortController();
  const scene = bindScene(canvas, device, controller.signal);
  const tile = scene.texture("icon", 80, 30, () => {});
  const view = { width: 640, height: 480, x: 0, y: 0, zoom: 1 };
  assert.equal(scene.texture("icon", 80, 30, () => assert.fail()), tile);
  scene.sprite("device", 1, tile, { x: 0, y: 0 });
  scene.draw(view);
  scene.sprite("device", 2, tile, { x: 100, y: 0 });
  scene.draw(view);
  assert.deepEqual(uploads.map(u => u.slice(0, 2)), [[0, 0], [0, 1], [0, 2], [0, 3]]);
  // 追加大图块时只读取新行，连续块首尾衔接。移动图元不重传任何图块。
  const last = uploads[0][3];
  uploads.length = 0;
  scene.texture("poster", 320, 300, () => {});
  scene.draw(view);
  const parts = uploads.filter(u => u[1] === 0);
  assert.equal(parts.length, 3);
  assert.equal(parts[0][2], last);
  assert.equal(parts[0][3], parts[1][2]);
  assert.equal(parts[1][3], parts[2][2]);
  scene.remove("device");
  controller.abort();
  scene.destroy();
  assert.deepEqual(calls, [["put", 1, 1], ["remove", 1, 1], ["put", 2, 1], ["remove", 2, 1], ["free"]]);
  assert.throws(() => scene.draw(view), /销毁/);
});

test("调用方取消后，自定义场景不会再初始化 WebGPU 或 2D 运行时", async () => {
  const { createScene, createGpuScene, createCanvas2DRenderer } = await import("./index.js");
  const signal = AbortSignal.abort();
  await assert.rejects(createScene({ signal }), { name: "AbortError" });
  await assert.rejects(createScene({ ownerDocument: { createElement() {} }, renderer: "unknown" }), /未知的渲染后端/);
  for (const create of [createGpuScene, createCanvas2DRenderer]) {
    await assert.rejects(create(null, { signal }), { name: "AbortError" });
  }
});

test("Canvas 2D 场景直接复用图集页和交互接口，尺寸变化后重新设置采样质量", async () => {
  const { bindScene } = await import("./scene.js");
  const pages = [], ctx = { imageSmoothingQuality: "low" };
  // 不提供像素读回、纹理上传或 WebGPU 上下文，确保回退时不依赖这些能力。
  const ownerDocument = {
    createElement: () => ({
      getContext: () => ({
        save() {}, translate() {}, scale() {}, beginPath() {}, rect() {}, clip() {}, restore() {},
      }),
    }),
  };
  const canvas = { ownerDocument, dataset: {} };
  const scene = bindScene(canvas, {
    set_page: (index, sheet) => pages.push([index, sheet]),
    graph_hit: () => new Uint32Array([1, 23, 0]),
    draw: () => 0, instances: () => 0, free() {},
  }, undefined, ctx);
  const view = { width: 200, height: 100, x: 0, y: 0, zoom: 0.25 };
  assert.equal(canvas.dataset.renderer, "canvas2d");
  assert.equal(scene.renderer, "canvas2d");
  assert.equal(scene.hitTest(10, 20, 1).id, 23);
  scene.texture("a", 10, 10, () => {});
  scene.texture("b", 10, 10, () => {});
  assert.equal(pages.length, 1);
  assert.equal(scene.draw(view).geometryBytes, 0);
  assert.equal(ctx.imageSmoothingQuality, "medium");
  ctx.imageSmoothingQuality = "low";
  scene.draw({ ...view, width: 300 });
  assert.equal(ctx.imageSmoothingQuality, "medium");
  scene.clear();
  assert.equal(pages[0][1].width, 0);
  scene.texture("a", 10, 10, () => {});
  assert.deepEqual(pages.map(([index]) => index), [0, 0]);
  assert.notEqual(pages[0][1], pages[1][1]);
  scene.destroy();
});

import { bindTopology } from "./topology.js";

test("场景的编号、图层映射和命中独立保存，不把非法的世界坐标传给 WASM", () => {
  const calls = [];
  const gpu = {
    graph_route(...args) { calls.push(args); },
    graph_hit() { return [2, 17, 1]; },
    graph_edges() { return false; },
  };
  const editor = bindTopology(gpu, new Map([["edge", {layer: 20, id: 8}]]));
  const preview = bindTopology(gpu, new Map());
  preview.setRoute(17, "edge");
  editor.setRoute(17, "edge", [1, 2, 3, 4]);
  assert.deepEqual(calls, [[17, 0, 0, new Float32Array()], [17, 20, 8, new Float32Array([1, 2, 3, 4])]]);
  assert.deepEqual(editor.hitTest(1, 2), {kind: "edge", id: 17, part: 1});
  assert.throws(() => editor.updateNodes([16777216, 1, 2, 3, 4]), RangeError);
  assert.throws(() => editor.updateEdges([1, 2, 2, 1, 1, 0, 0]), RangeError);
  assert.throws(() => editor.setParts(17, [1, 0, 1, NaN, 3]), RangeError);
  assert.throws(() => editor.zoomAt({x: 0, y: 0, zoom: 0}, 10, 10, 1), RangeError);
});
