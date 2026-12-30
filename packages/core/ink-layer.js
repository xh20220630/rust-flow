/**
 * 仅在宿主本来就要绘制的帧里截取选区。选区移动仍用浏览器合成，
 * 交错图层或缺少位图能力时沿用主场景的 GPU 位移。
 */
export function inkLayer(canvas, gpu) {
  let active;

  /** 快速松手可以直接取消尚未截取的选区。已挂载的选区先归还给主场景再撤下。 */
  function reset() {
    if (!active) return;
    if (active.attached) gpu.ink_pass(0, []);
    active.node?.remove();
    active = undefined;
  }

  /** 截取只占用一次额外提交，紧随其后的常规 draw 会恢复主画布，无需再单独绘制一次。 */
  function capture(state, view, camera) {
    const order = gpu.ink_pass(1, camera);
    if (!order) return reset();
    // 层级交错、超出视口或提前取消都无需创建合成画布。
    let bitmap, pending;
    try {
      state.node = canvas.ownerDocument.createElement("canvas");
      bitmap = state.node.getContext("bitmaprenderer");
      if (!bitmap || gpu.draw(canvas.width, canvas.height, camera, false) < 0) return reset();
      pending = createImageBitmap(canvas);
    } catch {
      // 可选的截图失败不能打断本帧的正常绘制。
      return reset();
    } finally {
      gpu.ink_pass(0, []);
    }
    const { node, schedule } = state;
    const { x, y, width, height, zoom } = view;
    state.view = view;
    state.front = order === 2;
    node.setAttribute("aria-hidden", "true");
    node.setAttribute("data-html2canvas-ignore", "");
    node.className = "ink-motion-layer";
    Object.assign(node.style, {
      position: "absolute", left: -x / zoom + "px", top: -y / zoom + "px",
      width: width / zoom + "px", height: height / zoom + "px",
      transform: state.transform, pointerEvents: "none", zIndex: getComputedStyle(canvas).zIndex,
    });
    pending.then(image => {
      if (state !== active || !canvas.parentElement) return image.close();
      try {
        bitmap.transferFromImageBitmap(image);
      } finally {
        image.close();
      }
      state.ready = true;
      schedule();
    }).catch(() => { if (state === active) reset(); });
  }

  return {
    reset,
    /** 建组只记录请求。松手、图元更新和导出都会先取消过期请求。 */
    start(schedule) {
      if (!schedule || !canvas.parentElement || typeof createImageBitmap !== "function") return;
      active = { schedule, transform: "" };
    },
    /** 同一帧内切换主场景和独立图层。缩放时恢复正常投影，平移沿用世界坐标原点。 */
    beforeDraw(view, camera) {
      if (!active) return;
      if (!active.view) return capture(active, view, camera);
      if (active.view.zoom !== view.zoom || active.view.dpr !== view.dpr) return reset();
      if (!active.ready || active.attached || !canvas.parentElement) return;
      if (active.front) canvas.after(active.node);
      else canvas.before(active.node);
      active.attached = true;
      gpu.ink_pass(2, []);
    },
    /** 保留首帧之前的位移。Rust 在原位截取选区，合成时只应用一次绝对偏移。 */
    shift(x, y) {
      if (!active) return false;
      active.transform = "translate(" + x + "px," + y + "px)";
      if (active.node) active.node.style.transform = active.transform;
      return active.attached === true;
    },
  };
}
