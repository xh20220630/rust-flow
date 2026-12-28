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
