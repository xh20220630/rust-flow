import { createFlowSdk } from "./flow-sdk.js";

const icons = {
  file: '<path d="M5 3h9l5 5v13H5zM14 3v6h5M9 13h6M9 17h4"/>',
  down: '<path d="m6 9 6 6 6-6"/>',
  undo: '<path d="M9 5 3 11l6 6M3 11h11a6 6 0 0 1 6 6v2"/>',
  redo: '<path d="m15 5 6 6-6 6M21 11H10a6 6 0 0 0-6 6v2"/>',
  ports: '<rect x="5" y="5" width="14" height="14" rx="3"/><path d="M2 12h6m8-3h6m-6 6h6"/>',
  open: '<path d="M3 18V5h7l2 3h8v3M3 19l3-7h16l-3 7z"/>',
  download: '<path d="M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5"/>',
  save: '<path d="M4 3h13l4 4v14H4zM8 3v6h8V3M8 21v-7h9v7"/>',
  restore: '<path d="M4 4v6h6M4 10a8.5 8.5 0 1 1 1 7M12 7v6l3 2"/>',
  code: '<path d="m7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16"/>',
  close: '<path d="m6 6 12 12M6 18 18 6"/>',
};
const icon = name => '<svg viewBox="0 0 24 24" aria-hidden="true">' + icons[name] + '</svg>';
const root = document.createElement("div");
root.id = "flow-editor";
root.hidden = true;
root.innerHTML = `
  <div class="fe-tools" role="toolbar" aria-label="画布编辑">
    <button id="fe-file" aria-expanded="false" aria-controls="fe-menu">${icon("file")}画布文件${icon("down")}</button>
    <i></i>
    <button id="fe-undo" title="撤销 (Ctrl+Z)" aria-label="撤销" disabled>${icon("undo")}</button>
    <button id="fe-redo" title="重做 (Ctrl+Shift+Z)" aria-label="重做" disabled>${icon("redo")}</button>
    <i></i>
    <button id="fe-ports" title="选择一个节点来配置端口">${icon("ports")}端口</button>
    <span id="fe-status" role="status">本地画布</span>
  </div>
  <div id="fe-menu" hidden>
    <button id="fe-open">${icon("open")}导入画布<kbd>Ctrl O</kbd></button>
    <button id="fe-export">${icon("download")}导出画布 JSON<kbd>Ctrl ⇧ S</kbd></button>
    <hr>
    <button id="fe-save">${icon("save")}保存到本机<kbd>Ctrl S</kbd></button>
    <button id="fe-restore">${icon("restore")}恢复手动存档</button>
    <hr>
    <button id="fe-schema">${icon("code")}查看画布结构<kbd>v1</kbd></button>
    <p>选中节点后可用 Ctrl+C、X、V 复制、剪切和粘贴。</p>
  </div>
  <input type="file" accept="application/json,.json" hidden id="fe-input">
  <dialog id="fe-dialog" aria-labelledby="fe-title">
    <header><h2 id="fe-title"></h2><button aria-label="关闭" id="fe-close">${icon("close")}</button></header>
    <main id="fe-body"></main>
    <p id="fe-error" role="alert" hidden></p>
    <footer id="fe-actions"></footer>
  </dialog>
  <div id="fe-toast" role="status" hidden></div>`;
document.body.append(root);
const el = id => root.querySelector("#fe-" + id);
const dialog = el("dialog");
const menu = el("menu");
let timer;
function toast(text, error = false) {
  const box = el("toast");
  box.textContent = text;
  box.classList.toggle("fe-danger", error);
  box.hidden = false;
  clearTimeout(timer);
  timer = setTimeout(() => box.hidden = true, error ? 5500 : 2600);
}

function status(text, error = false) {
  el("status").textContent = text;
  el("status").title = text;
  el("status").classList.toggle("fe-danger", error);
}
document.addEventListener("flow-storage", e => status(e.detail.text, e.detail.error));

function showMenu(show) {
  menu.hidden = !show;
  el("file").setAttribute("aria-expanded", String(show));
}
function errorMessage(error) {
  if (dialog.open) {
    el("error").textContent = error.message || String(error);
    el("error").hidden = false;
  } else toast(error.message || String(error), true);
}
function action(id, fn) {
  el(id).onclick = async () => {
    showMenu(false);
    try { await fn(); } catch (error) { errorMessage(error); }
    if (!dialog.open) document.querySelector("canvas")?.focus();
  };
}
function showDialog(title, body, buttons) {
  el("title").textContent = title;
  el("body").innerHTML = body;
  el("actions").innerHTML = buttons;
  el("error").hidden = true;
  dialog.showModal();
}
function download(text) {
  const url = URL.createObjectURL(new Blob([text], { type: "application/json" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = "canvas-" + new Date().toISOString().replace(/[:.]/g, "-") + ".flow.json";
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 30000);
}

function structure(sdk) {
  const data = sdk.exportDocument();
  const count = Object.keys(data.assets).length;
  const summary = data.nodes.length + " 个节点 · " + data.edges.length + " 条连线 · " + count + " 张图片";
  showDialog("画布结构", `
    <div class="fe-meta"><b>flow-studio / v1</b><span>${summary}</span></div>
    <p>节点、端口和连线使用稳定 ID。文件同时保存视口、选区、节点类型和内嵌资源。</p>
    <pre tabindex="0"></pre><p id="fe-truncated" hidden>预览只展示开头部分，导出时会保留完整内容。</p>`,
    '<a href="/flow-document.schema.json" download>下载 JSON Schema</a><a href="/branch.flow.json" download>下载分支示例</a><button id="fe-full" class="fe-primary">导出完整画布</button>');
  const limit = 32000;
  const preview = JSON.stringify(data, (key, value) => key === "assets" && value === data.assets
    ? Object.fromEntries(Object.entries(value).map(([id, str]) => [id, "Base64 · " + str.length + " 字符"])) : value, 2);
  el("truncated").hidden = preview.length <= limit && !count;
  root.querySelector("pre").textContent = preview.slice(0, limit);
  action("full", () => download(sdk.exportDocumentJson()));
}

function ports(sdk) {
  const selected = sdk.getGraph().selection.nodes;
  if (selected.length !== 1) return toast("请先在画布上选中一个节点");
  const node = sdk.getNode(selected[0]);
  if (node.kind === "note") return toast("备注节点没有连接端口");
  const rev = sdk.getHistory().revision;
  showDialog("连接端口", `
    <div class="fe-meta"><b id="fe-node"></b><span>位置沿横边从左到右，沿竖边从上到下。</span></div>
    <div class="fe-port-scroll">
      <div class="fe-row fe-head"><span>端口 ID</span><span>方向</span><span>所在边</span><span>位置 %</span><span>数据类型</span><span>连接上限</span><span></span></div>
      <div id="fe-rows"></div>
    </div>
    <button id="fe-add">＋ 添加端口</button>
    <p>留空表示任意类型或不限数量。修改已连接端口的 ID 或方向前，请先删除对应连线。</p>`,
    '<button id="fe-cancel">取消</button><button id="fe-apply" class="fe-primary">应用更改</button>');
  el("node").textContent = node.title;
  function add(p) {
    const row = document.createElement("div");
    row.className = "fe-row";
    row.innerHTML = `<input aria-label="端口 ID" required><select aria-label="方向"><option value="input">输入</option><option value="output">输出</option></select>
      <select aria-label="所在边"><option value="left">左侧</option><option value="right">右侧</option><option value="top">顶部</option><option value="bottom">底部</option></select>
      <input aria-label="位置百分比" type="number" step="any" required min="0" max="100"><input aria-label="数据类型" placeholder="任意">
      <input aria-label="连接上限" type="number" min="1" step="1" placeholder="不限">
      <button title="移除此端口" aria-label="移除端口">${icon("close")}</button>`;
    const [id, dir, side, pos, type, max, remove] = row.children;
    id.value = p.id;
    dir.value = p.direction;
    if (["trigger", "output"].includes(node.kind)) dir.disabled = true;
    side.value = p.side;
    pos.value = Number((p.offset * 100).toFixed(5));
    type.value = p.dataType ?? "";
    max.value = p.maxConnections ?? "";
    remove.onclick = () => row.remove();
    el("rows").append(row);
  }
  node.ports.forEach(add);
  el("add").onclick = () => {
    const rows = [...el("rows").children];
    let i = 1;
    while (rows.some(row => row.children[0].value === "port" + i)) i++;
    const isInput = node.kind === "output";
    const side = isInput ? "left" : "right";
    const occupied = rows.filter(row => row.children[2].value === side).map(row => +row.children[3].value);
    const slots = [0, ...occupied.sort((a, b) => a - b), 100];
    let best = 0;
    for (let j = 1; j < slots.length - 1; j++) if (slots[j+1] - slots[j] > slots[best+1] - slots[best]) best = j;
    add({ id: "port" + i, direction: isInput ? "input" : "output", side, offset: (slots[best] + slots[best+1]) / 200 });
    el("rows").lastChild.firstChild.select();
  };
  action("cancel", () => dialog.close());
  action("apply", async () => {
    if (sdk.getHistory().revision !== rev) throw new Error("画布已更改，请重新打开端口配置");
    for (const input of el("rows").querySelectorAll("input")) if (!input.reportValidity()) return;
    const list = [...el("rows").children].map(row => {
      const [id, dir, side, pos, type, max] = row.children;
      return { id: id.value.trim(), direction: dir.value, side: side.value, offset: +pos.value/100,
        dataType: type.value.trim() || null, maxConnections: max.value ? +max.value : null };
    });
    if (!await sdk.updateNode(node.id, { ports: list })) throw new Error("节点已删除");
    dialog.close();
    toast("端口已更新");
  });
}

async function mount() {
  const sdk = await createFlowSdk({ timeoutMs: 60000 });
  const history = () => {
    const h = sdk.getHistory();
    el("undo").disabled = !h.canUndo;
    el("redo").disabled = !h.canRedo;
    el("save").disabled = el("restore").disabled = h.temporary;
    if (h.temporary) status("临时画布");
    else if (el("status").textContent === "临时画布") status("本地画布");
  };
  history();
  sdk.on("document:change", history);
  el("file").onclick = () => showMenu(menu.hidden);
  document.addEventListener("pointerdown", e => { if (!root.contains(e.target)) showMenu(false); }, true);
  action("close", () => dialog.close());
  dialog.onclose = () => document.querySelector("canvas")?.focus();
  action("undo", () => sdk.undo());
  action("redo", () => sdk.redo());
  action("ports", () => ports(sdk));
  action("open", () => el("input").click());
  action("export", () => download(sdk.exportDocumentJson()));
  action("save", async () => { await sdk.save(); status("已保存到本机"); toast("已保存手动存档"); });
  action("restore", async () => toast(await sdk.restore() ? "已恢复手动存档，可撤销" : "本机尚无手动存档"));
  action("schema", () => structure(sdk));
  el("input").onchange = async () => {
    const file = el("input").files[0];
    el("input").value = "";
    if (!file) return;
    try {
      const rev = sdk.getHistory().revision;
      const text = await file.text();
      if (rev !== sdk.getHistory().revision) throw new Error("读取文件时画布已更改，请重新导入");
      sdk.importDocument(text);
      toast(sdk.getHistory().temporary ? "已导入临时画布，返回前请导出更改" : "已导入 " + file.name + "，可撤销");
    } catch (error) { errorMessage(error); }
  };
  window.addEventListener("keydown", e => {
    if (dialog.open) return;
    // GPUI 在画布聚焦后把键盘事件交给透明的输入法代理。
    if (e.target.closest?.("input,textarea,select,[contenteditable=true]") &&
        !(e.target.tagName === "TEXTAREA" && e.target.style.opacity === "0")) return;
    if (e.key === "Escape" && !menu.hidden) { showMenu(false); return; }
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const clip = { c: "copySelection", x: "cutSelection", v: "paste" }[e.key.toLowerCase()];
    if (clip && !e.shiftKey && !window.getSelection()?.toString()) {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (sdk[clip]() && clip === "copySelection") toast("已复制到画布剪贴板");
      return;
    }
    const shortcut = { z: e.shiftKey ? "redo" : "undo", y: "redo", s: e.shiftKey ? "export" : "save", o: "open" }[e.key.toLowerCase()];
    if (!shortcut) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    el(shortcut).click();
  }, true);
  root.hidden = false;
}
mount().catch(error => { root.hidden = false; status("初始化失败", true); errorMessage(error); });
