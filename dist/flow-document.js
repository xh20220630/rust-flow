// WASM 在 GPUI 实体更新中发出事件。退出当前调用栈后再交给订阅者，允许回调安全读取 SDK。
const events = new EventTarget();
window.addEventListener("flow-editor-event", event => {
  const payload = event.payload;
  queueMicrotask(() => {
    const { name, detail } = JSON.parse(payload);
    events.dispatchEvent(new CustomEvent(name, { detail }));
  });
});

const params = new URLSearchParams(location.search);
const workspace = params.get("workspace") || "default";
const isolated = params.has("example") || params.get("persist") === "0";
let connection;
function database() {
  if (!connection) connection = new Promise((resolve, reject) => {
    const open = indexedDB.open("flow-studio", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("documents");
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
    open.onblocked = () => reject(new Error("其他标签页占用了本地画布存储"));
  });
  return connection;
}

async function storage(slot, text) {
  const db = await database();
  return new Promise((resolve, reject) => {
    const write = text !== undefined;
    const tx = db.transaction("documents", write ? "readwrite" : "readonly");
    const store = tx.objectStore("documents");
    const key = [workspace, slot];
    const req = write ? store.put(text, key) : store.get(key);
    if (write && slot === "saved") store.put(text, [workspace, "draft"]);
    tx.oncomplete = () => resolve(req.result);
    tx.onabort = () => reject(tx.error || new Error("读写本地画布失败"));
  });
}

function subscribe(sdk) {
  const listeners = new Map();
  sdk.off = (name, handler) => {
    const group = listeners.get(name);
    if (!group?.has(handler)) return;
    events.removeEventListener(name, group.get(handler));
    group.delete(handler);
  };
  sdk.on = (name, handler) => {
    if (typeof handler !== "function") throw new TypeError("需要事件处理函数");
    sdk.off(name, handler);
    if (!listeners.has(name)) listeners.set(name, new Map());
    const fn = event => handler(event.detail);
    listeners.get(name).set(handler, fn);
    events.addEventListener(name, fn);
    return () => sdk.off(name, handler);
  };
  sdk.once = (name, handler) => {
    const off = sdk.on(name, data => { off(); handler(data); });
    return off;
  };
  const free = sdk.free.bind(sdk);
  sdk.free = () => {
    for (const [name, group] of listeners) for (const fn of group.values()) events.removeEventListener(name, fn);
    listeners.clear();
    free();
  };
}

let initialized;
const status = (text, error = false) => {
  document.dispatchEvent(new CustomEvent("flow-storage", { detail: { text, error } }));
};

async function start(sdk) {
  if (isolated) return;
  let timer, pending = false, saving = 0;
  let temporary = false;
  try {
    const text = await storage("draft");
    const restored = text && sdk.restoreDraft(text);
    await Promise.resolve();
    temporary = sdk.getHistory().temporary;
    status(restored ? "已恢复草稿" : "自动保存已开启");
  } catch (error) {
    status("恢复失败 · " + error.message, true);
    return;
  }
  const flush = async () => {
    clearTimeout(timer);
    if (!pending) return;
    const current = ++saving;
    pending = false;
    try {
      await storage("draft", sdk.exportDraftJson());
      if (!temporary && !pending && current === saving) status("已自动保存");
    } catch (error) {
      pending = true;
      status("保存失败 · " + error.message, true);
    }
  };
  function schedule() {
    if (temporary) return;
    if (!pending) status("等待保存");
    pending = true;
    clearTimeout(timer);
    timer = setTimeout(flush, 500);
  }
  sdk.on("document:change", event => {
    temporary = event.temporary;
    if (temporary && event.action === "switch") flush();
    else schedule();
  });
  sdk.on("viewport:change", schedule);
  sdk.on("selection:change", schedule);
  document.addEventListener("visibilitychange", () => { if (document.hidden) flush(); });
  window.addEventListener("pagehide", flush);
}

export function startDocuments() {
  if (!initialized) {
    const sdk = new wasmBindings.FlowSdk();
    subscribe(sdk);
    initialized = start(sdk);
  }
  return initialized;
}

export function attachDocuments(sdk) {
  subscribe(sdk);
  sdk.save = async () => {
    if (sdk.getHistory().temporary) throw new Error("压力测试为临时画布，请使用导出画布");
    const text = sdk.exportDocumentJson();
    await storage("saved", text);
    return true;
  };
  sdk.restore = async () => {
    if (sdk.getHistory().temporary) throw new Error("请先返回画布");
    const revision = sdk.getHistory().revision;
    const text = await storage("saved");
    if (!text) return false;
    if (sdk.getHistory().revision !== revision) throw new Error("画布已更改，请重新恢复");
    sdk.importDocument(text);
    return true;
  };
  // 只接受已准备好的同步命令，等待图片或 renderer 时不占用编辑事务。
  sdk.applyBatch = commands => {
    if (!Array.isArray(commands)) throw new TypeError("批量操作需要命令数组");
    const raw = wasmBindings.FlowSdk.prototype;
    const allowed = ["addNode", "updateNode", "removeNode", "addEdge", "removeEdge", "clear"];
    sdk.beginBatch();
    try {
      const result = commands.map(({ op, args }) => {
        if (!allowed.includes(op) || !Array.isArray(args)) throw new Error("无效批量操作 " + op);
        if ((op === "addNode" && args[0]?.data !== undefined) ||
            (op === "updateNode" && args[1]?.data !== undefined)) {
          throw new Error("批次需要已编译的绘制内容，请在批次外处理 data");
        }
        const value = raw[op].apply(sdk, args);
        if (value === false) throw new Error("批量操作找不到目标 " + op);
        return value;
      });
      sdk.endBatch(true);
      return result;
    } catch (error) {
      sdk.endBatch(false);
      throw error;
    }
  };
  return sdk;
}
