// 在单独的 ?persist=0 测试页面中运行，避免影响本机草稿。
export async function checkEditor() {
  if (new URLSearchParams(location.search).get("persist") !== "0") throw Error("需要隔离的测试页面");
  const s = await FlowSDK.create();
  const initial = s.exportDocumentJson();
  const changes = [];
  let checks = 0;
  function assert(condition, message) {
    if (!condition) throw Error(message);
    checks++;
  }
  function rejects(fn, message) {
    const before = s.exportDocumentJson();
    const revision = s.getHistory().revision;
    let rejected = false;
    try { fn(); } catch { rejected = true; }
    assert(rejected && s.exportDocumentJson() === before && s.getHistory().revision === revision, message);
  }
  try {
    const off = s.on("document:change", e => changes.push(e.action));
    let once = 0;
    s.once("node:add", () => once++);
    s.clear();
    const input = { id: "text", direction: "input", dataType: "text", side: "top", offset: 0.35 };
    const output = { id: "answer", direction: "output", dataType: "text", side: "bottom", offset: 0.7, maxConnections: 1 };
    s.addNode({ id: "a", title: "发送", ports: [output, { ...output, id: "photo", dataType: "image", offset: 0.3 }] });
    s.addNode({ id: "b", title: "接收", ports: [input] });
    s.addNode({ id: "c", title: "备用", ports: [input] });
    const edge = { source: "a", sourcePort: "answer", target: "b", targetPort: "text" };
    const id = s.addEdge(edge);
    await Promise.resolve();
    assert(once === 1 && changes.includes("addEdge"), "事件订阅");
    off();
    const count = changes.length;
    assert(s.addEdge(edge) === id && s.getGraph().edges.length === 1, "重复边应复用");
    rejects(() => s.addEdge({ ...edge, target: "c" }), "连接上限");
    rejects(() => s.addEdge({ ...edge, sourcePort: "photo" }), "类型校验");
    rejects(() => s.addEdge({ ...edge, sourcePort: undefined }), "多输出歧义");
    rejects(() => s.updateNode("b", { title: "失败", ports: [] }), "不能移除已使用端口");
    s.updateNode("b", { ports: [{ ...input, offset: 0.6 }] });
    assert(s.undo() && s.getNode("b").ports[0].offset < 0.4 && s.redo(), "端口撤销重做");
    const beforeDelete = s.exportDocumentJson();
    s.removeNode("a");
    assert(s.getGraph().edges.length === 0 && s.undo() && s.exportDocumentJson() === beforeDelete, "删除恢复端口和边");
    assert(s.redo() && !s.getNode("a") && s.undo(), "重做删除");
    const batch = [{ op: "updateNode", args: ["a", { title: "修改", x: 22, y: 42 }] },
      { op: "removeNode", args: ["c"] }];
    rejects(() => s.applyBatch([...batch, { op: "addEdge", args: [{ source: "a", target: "missing" }] }]), "批次回滚");
    rejects(() => s.applyBatch([{ op: "updateNode", args: ["a", { data: { title: "未编译" } }] }]), "批次拒绝未编译数据");
    s.applyBatch(batch);
    assert(s.undo() && s.exportDocumentJson() === beforeDelete && s.redo() && !s.getNode("c"), "批次一次撤销");
    assert(s.undo(), "恢复批次");
    s.updateNode("b", { title: "新编辑" });
    assert(!s.redo(), "新编辑丢弃重做分支");
    const doc = s.exportDocument();
    doc.selection = { nodes: doc.nodes.slice(0, 2).map(n => n.id), edges: [] };
    s.importDocument(doc);
    assert(s.copySelection() && s.paste() && s.getGraph().edges.length === 2, "复制内部边");
    assert(s.undo() && s.getGraph().nodes.length === 3 && s.redo(), "粘贴撤销重做");
    assert(s.cutSelection() && s.getGraph().edges.length === 1 && s.undo(), "剪切与恢复");
    rejects(() => s.importDocument({ ...doc, version: 20 }), "拒绝未知版本");
    rejects(() => s.importDocument({ ...doc, nodes: [...doc.nodes, doc.nodes[0]] }), "拒绝重复节点");
    rejects(() => s.importDocument({ ...doc, edges: [{ ...doc.edges[0], target: 99999 }] }), "拒绝悬空边");
    rejects(() => s.importDocument({ ...doc, edges: [{ ...doc.edges[0], sourcePort: "photo" }] }), "导入验证端口");
    s.defineNodeType("mediaTest", { baseKind: "action", render: ({ data }) => ({ type: "div", children: [
      data.title, { type: "img", props: { src: "/analyze.png", style: { width: 40, height: 40 } } }
    ] }) });
    await s.addNode({ type: "mediaTest", id: "img", data: { title: "中文图片" } });
    const saved = s.exportDocumentJson();
    const portable = JSON.parse(saved);
    assert(Object.keys(portable.assets).length === 1 && portable.nodes.at(-1).renderSpec.version === 2, "内嵌图片和渲染树");
    rejects(() => s.importDocument({ ...portable, assets: {} }), "缺图不替换原文档");
    s.clear();
    s.importDocument(saved);
    assert(s.exportDocumentJson() === saved && s.getNode("img").props.title === "中文图片", "文件无损往返");
    assert(s.undo() && !s.getGraph().nodes.length && s.redo() && s.exportDocumentJson() === saved, "导入撤销重做");
    await Promise.resolve();
    assert(changes.length === count, "取消订阅");
    const sample = await fetch("/branch.flow.json").then(response => response.json());
    s.importDocument(sample);
    assert(s.getNode("n2").ports.length === 3 && s.getGraph().edges[1].sourcePort === "yes", "导入分支示例");
    for (let i = 0; i < 102; i++) s.updateNode("n2", { title: String(i) });
    let steps = 0;
    while (s.undo() && steps < 110) steps++;
    assert(steps === 100 && s.getNode("n2").title === "1", "历史记录有界");
    return { checks, bytes: saved.length };
  } finally {
    s.importDocument(initial);
    s.free();
  }
}
