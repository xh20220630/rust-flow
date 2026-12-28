// 在 wgpu 预览页运行。用真实文件选择事件覆盖与编辑器相同的画布协议。
export async function checkMedia() {
  const { mediaDocument } = await import("/custom-node-example.js");
  const doc = await mediaDocument();
  const el = id => document.getElementById(id);
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const queue = GPUQueue.prototype;
  const original = queue.writeTexture;
  let uploads = 0, checks = 0;
  function assert(ok, message) {
    if (!ok) throw Error(message);
    checks++;
  }
  async function open(data) {
    const transfer = new DataTransfer();
    transfer.items.add(new File([JSON.stringify(data)], "test.flow.json", { type: "application/json" }));
    el("document-file").files = transfer.files;
    el("document-file").dispatchEvent(new Event("change"));
    for (let i = 0; i < 120; i++) {
      await frame();
      if (!el("loading").hidden || uploads) return;
    }
    throw Error("未收到画布绘制结果");
  }
  queue.writeTexture = function() {
    uploads++;
    return original.apply(this, arguments);
  };
  try {
    assert(Object.keys(doc.assets).length === 3, "本地图片资源不全");
    await open(doc);
    assert(el("graph").textContent.startsWith("3 个节点") && uploads === 1, "图文画布载入失败");
    const canvas = el("gpu-canvas");
    const r = canvas.getBoundingClientRect();
    const pointer = (type, dx) => canvas.dispatchEvent(new PointerEvent(type, {
      clientX: r.x + r.width / 2 + dx, clientY: r.y + r.height / 2, pointerId: 1, button: 0,
    }));
    uploads = 0;
    pointer("pointerdown", 0);
    await frame();
    pointer("pointermove", 31);
    await frame();
    assert(el("nodes").textContent === "1" && el("edges").textContent === "2", "拖动时更新了无关节点");
    pointer("pointerup", 31);
    for (const id of ["percent", "plus", "plus", "minus", "minus", "fit"]) {
      el(id).click();
      await frame();
      assert(el("geometry").textContent === "0 B", "缩放重复提交了图元");
    }
    assert(uploads === 0, "拖动或缩放重复上传纹理");
    await open({ ...doc, assets: {} });
    assert(!el("loading").hidden && el("graph").textContent.startsWith("3 个节点"), "缺图时未拒绝导入");
    el("fit").click();
    await frame();
    const spec = doc.nodes[1].renderSpec;
    const ink = { r: 0.12, g: 0.18, b: 0.32, a: 1 };
    spec.tree.children = [
      { kind: "text", text: "Flow · 字体排版\nCafé · é · 世界", style: { fontSize: 18, lineHeight: 26, textAlign: "center" } },
      { kind: "text", text: "שלום · العربية · 123", style: { fontSize: 16, lineHeight: 24, textAlign: "right", color: ink } },
      { kind: "image", assetId: doc.nodes[0].renderSpec.tree.children[1].assetId, style: { width: "100%", height: 116, objectFit: "contain", borderRadius: [16, 0, 16, 0] } },
      { kind: "text", text: "hidden", style: { display: "none" } },
    ];
    const first = doc.nodes[0];
    const bounds = { x: 12, y: 12, width: 280, height: 170 };
    first.renderSpec = { version: 1, ...first.size, ops: [
      { kind: "group", bounds, clip: true, children: [
        { kind: "image", bounds: { ...bounds, width: 360 }, radii: [12, 12, 12, 12], fit: "cover", assetId: doc.nodes[2].renderSpec.tree.children[1].assetId },
      ] },
      { kind: "text", bounds: { x: 12, y: 192, width: 290, height: 26 }, text: "RenderSpec v1 · 裁剪", fontSize: 16, color: ink },
    ] };
    await open(doc);
    assert(uploads === 1 && el("loading").hidden, "混合模板导入失败 · " + el("loading").textContent);
    return { checks, uploads };
  } finally {
    queue.writeTexture = original;
  }
}
