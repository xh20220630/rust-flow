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

test("调用方取消后不再初始化绘制后端", async () => {
  const { createScene, createGpuScene, createCanvas2DRenderer } = await import("./index.js");
  const signal = AbortSignal.abort();
  await assert.rejects(createScene({ signal }), { name: "AbortError" });
  await assert.rejects(createScene({ ownerDocument: { createElement() {} }, renderer: "unknown" }), /未知的渲染后端/);
  await assert.rejects(createScene({ ownerDocument: { createElement() {} }, renderer: "canvas2d" }), /未知的渲染后端/);
  for (const create of [createGpuScene, createCanvas2DRenderer]) {
    await assert.rejects(create(null, { signal }), { name: "AbortError" });
  }
});

test("WebGL2 场景公开真实后端且共用 WASM 交互，取消时只释放一次", async () => {
  const { bindScene } = await import("./scene.js");
  // 主画布不提供 2D 上下文，图元及命中仍使用原有 Rust 接口。
  const canvas = { dataset: {} };
  const controller = new AbortController();
  let releases = 0;
  const scene = bindScene(canvas, {
    graph_hit: () => new Uint32Array([1, 23, 0]),
    draw: () => 72, instances: () => 1, free() { releases++; },
  }, controller.signal, "webgl2");
  assert.equal(canvas.dataset.renderer, "webgl2");
  assert.equal(scene.renderer, "webgl2");
  assert.equal(scene.hitTest(10, 20, 1).id, 23);
  const view = { width: 200, height: 100, x: 0, y: 0, zoom: 0.25 };
  assert.deepEqual(scene.draw(view), { geometryBytes: 72, instances: 1 });
  controller.abort();
  scene.destroy();
  assert.equal(releases, 1);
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

test("笔迹槽位在重建字形图集时保留，命中、框选、扫擦和移动共享同一个键", async () => {
  const { bindScene } = await import("./scene.js");
  const key = {}, calls = [];
  const device = {
    ink_set: (layer, id, line, cuts, options) => calls.push([layer, id, ...line, ...cuts, options[14]]),
    ink_hit: () => 1,
    ink_query: () => new Uint32Array([1]),
    ink_erase: () => new Uint32Array([1, 30, 90, 1, 210, 300]),
    ink_objects: () => new Float64Array([10, 4, 1, 15, 7, 0]),
    ink_group: ids => calls.push([...ids]),
    ink_shift: (x, y) => calls.push([x, y]),
    remove: (layer, id) => calls.push([layer, id]),
    free: () => {},
  };
  const scene = bindScene({ dataset: {} }, device);
  scene.setInk(key, 8, [4, 4, 100, 4], { color: [1, 0, 0, 1], cuts: [100, 200], brush: "handdrawn" });
  assert.deepEqual(calls[0], [8, 1, 4, 4, 100, 4, 100, 200, 2]);
  scene.clear({ keepInk: true });
  assert.equal(scene.hitInk(4, 4), key);
  assert.deepEqual(scene.queryInk({left:0, top:0, right:80, bottom:10}), [key]);
  assert.deepEqual(scene.eraseInk([10, 4], 14, 1).get(key), [[30, 90], [210, 300]]);
  assert.deepEqual(scene.eraseInkObjects([10, 4, 15, 7], 1), [{ x: 10, y: 4, key }, { x: 15, y: 7, key: null }]);
  scene.groupInk([key]);
  scene.shiftInk(45, -8);
  scene.groupInk([]);
  scene.clear();
  assert.deepEqual(calls.slice(1), [[1], [45,-8], [], [8,1]]);
  assert.equal(scene.hitInk(4, 4), null);
  scene.destroy();
});

test("选区复用宿主的绘制帧，快速松手不截屏，首帧前的位移只应用一次", async () => {
  const { bindScene } = await import("./scene.js");
  const passes = [], calls = [], draws = [];
  let created = 0;
  const node = {
    style: {}, setAttribute() {}, remove: () => calls.push("remove"),
    getContext: () => ({ transferFromImageBitmap: () => calls.push("transfer") }),
  };
  const canvas = { dataset: {}, ownerDocument: { createElement() { created++; return node; } }, parentElement: {}, before: () => calls.push("attach") };
  let pass = 0;
  const scene = bindScene(canvas, {
    ink_pass(next) { passes.push(next); pass = next; return 1; },
    ink_group() {}, ink_set() {}, ink_shift() {}, instances: () => 1, free() {},
    draw() { draws.push(pass); return 0; },
  });
  // 模拟浏览器的异步位图交接，结束后恢复进程全局环境。
  const globals = { createImageBitmap: globalThis.createImageBitmap, getComputedStyle: globalThis.getComputedStyle };
  try {
    globalThis.createImageBitmap = async () => ({ close() {} });
    globalThis.getComputedStyle = () => ({ zIndex: "3" });
    const camera = { width: 200, height: 150, x: 0.1, y: 0, dpr: 2, zoom: 1 };
    const schedule = () => calls.push("schedule");
    scene.setInk("a", 1, [0, 0, 10, 5], { color: [0, 0, 0, 1] });
    scene.draw(camera);
    scene.groupInk(["a"], [], schedule);
    scene.groupInk([]);
    assert.deepEqual(draws, [0]);
    assert.equal(created, 0);
    calls.length = 0;
    scene.groupInk(["a"], [], schedule);
    scene.shiftInk(10, 5);
    scene.draw(camera);
    assert.deepEqual(draws, [0, 1, 0]);
    await Promise.resolve();
    scene.draw({ ...camera, x: 0 });
    assert.deepEqual(passes, [1, 0, 2]);
    assert.deepEqual(calls, ["schedule", "transfer", "schedule", "attach"]);
    assert.equal(node.style.transform, "translate(10px,5px)");
    scene.draw({ ...camera, zoom: 2 });
    assert.equal(calls.at(-1), "remove");
    assert.deepEqual(passes, [1, 0, 2, 0]);
    // 缩小视口会改变可见范围，不能用旧尺寸截取一张被裁掉的选区。
    scene.groupInk(["a"], [], schedule);
    scene.draw({ ...camera, width: 100 });
    assert.equal(created, 1);
    assert.deepEqual(passes, [1, 0, 2, 0]);
  } finally {
    scene.destroy();
    for (const [name, old] of Object.entries(globals)) {
      if (old === undefined) delete globalThis[name];
      else globalThis[name] = old;
    }
  }
});

test("连续落笔只提交新增点和局部 GPU 表面，结束和销毁释放预览", async () => {
  const { bindScene } = await import("./scene.js");
  const calls = [];
  const overlay = { style: {}, setAttribute() {}, remove() { this.parentElement = null; } };
  const canvas = { dataset: {}, parentElement: {}, ownerDocument: { createElement: () => overlay },
    after(node) { node.parentElement = this.parentElement; } };
  const main = { draw() { calls.push("main"); return 0; }, instances: () => 0, free() {} };
  const layer = {
    ink_append(xy, style) { calls.push([xy.length, style.length]); },
    ink_present(w, h) { calls.push(w * h); return true; },
    free() { calls.push("release"); },
  };
  const scene = bindScene(canvas, main, null, "webgl2", async () => layer);
  scene.draw({ x: 0, y: 0, width: 1600, height: 1000, zoom: 1 });
  await scene.prepareInk();
  scene.appendInk([50, 80], { color: [0.2, 0.5, 0.9, 1], weight: 2 });
  scene.appendInk([55, 88, 66, 92]);
  scene.appendInk([79, 90]);
  assert.equal(calls.filter(x => x === "main").length, 1);
  assert.deepEqual(calls.filter(Array.isArray).map(a => a[0]), [2, 4, 2]);
  assert.ok(calls.filter(Number.isFinite).every(area => area < 256 * 256));
  assert.equal(overlay.parentElement, canvas.parentElement);
  scene.endInk();
  assert.equal(overlay.parentElement, null);
  scene.destroy();
  assert.equal(calls.at(-1), "release");
});

test("预热时开始的笔迹只移交一次，收笔等待静态场景呈现", async () => {
  const { bindScene } = await import("./scene.js");
  const calls = [];
  const node = { style: {}, setAttribute() {}, remove() { this.parentElement = null; } };
  const canvas = { dataset: {}, parentElement: {}, ownerDocument: { createElement: () => node },
    after(layer) { layer.parentElement = this.parentElement; } };
  const main = {
    draw: () => 0, instances: () => 0, free() {},
    ink_set(layer, id, points) { calls.push(["fallback", points.length]); },
    remove() { calls.push(["remove"]); },
  };
  let resolve;
  const scene = bindScene(canvas, main, null, "webgpu", () => new Promise(done => { resolve = done; }));
  const camera = { x: 0, y: 0, width: 1600, height: 900, zoom: 1 };
  scene.draw(camera);
  const ready = scene.prepareInk();
  scene.appendInk([15, 16], { color: [0, 0, 0, 1] });
  resolve({
    ink_append(points) { calls.push(["append", points.length]); },
    ink_present: () => true, free() {},
  });
  await ready;
  scene.appendInk([20, 18, 23, 24]);
  scene.appendInk([27, 26]);
  assert.deepEqual(calls, [["fallback", 2], ["append", 2], ["remove"], ["append", 4], ["append", 2]]);
  scene.endInk(true);
  assert.equal(node.parentElement, canvas.parentElement);
  scene.draw(camera);
  assert.equal(node.parentElement, null);
  scene.destroy();
});

test("离开正在预热的实验后释放交互表面，禁止迟到的笔画", async () => {
  const { bindScene } = await import("./scene.js");
  const doc = { createElement: () => ({ style: {}, setAttribute() {}, remove() {} }) };
  let freed = 0;
  const scene = bindScene({ ownerDocument: doc, dataset: {} }, { free() {} }, null,
    "webgl2", async () => ({ free() { freed++; } }));
  const ready = scene.prepareInk();
  scene.destroy();
  assert.equal(await ready, false);
  assert.equal(freed, 1);
  assert.throws(() => scene.appendInk([0,0], { color: [1,0,0,1] }), /已销毁/);
});
