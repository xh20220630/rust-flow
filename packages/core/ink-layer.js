/**
 * 完全处于视口内的大选区复用 Rust GPU 渲染的透明帧。浏览器合成器仅做整层位移，
 * 不需要额外 GPU 设备，也不经 Canvas 2D 读回或重绘。交错图层仍由正常着色器投影。
 */
export function inkLayer(canvas, gpu) {
  let view, active;

  /** 协作修改、图层切换、导出和结束手势都先恢复正常投影，过期的异步结果必须释放。 */
  function reset() {
    if (!active) return;
    if (active.attached) gpu.ink_pass(0, []);
    active.node.remove();
    active = undefined;
  }
  return {
    reset,
    /** 选区已完整绘入世界坐标层。滚动或对齐像素仅改变视口原点，不改变该层的世界位置。 */
    camera(next) {
      if (active && (view.zoom !== next.zoom || view.dpr !== next.dpr)) reset();
      view = next;
    },
    /** 使用原相机渲染一次选中图元，同一任务内恢复主场景，避免中途只显示选区。 */
    start(schedule) {
      if (!view || !schedule || !canvas.parentElement || typeof createImageBitmap !== "function") return;
      const node = canvas.ownerDocument.createElement("canvas");
      const bitmap = node.getContext("bitmaprenderer");
      const { width, height, x, y, zoom, dpr } = view;
      const camera = new Float32Array([x, y, zoom, dpr]);
      const order = bitmap && gpu.ink_pass(1, camera);
      if (!order) return;
      const project = () => gpu.draw(canvas.width, canvas.height, camera, false);
      let pending;
      try {
        if (project() < 0) return;
        pending = createImageBitmap(canvas);
      } catch {
        // 可选合成层不可用时，正常的 GPU 移动不依赖该能力。
        return;
      } finally {
        gpu.ink_pass(0, []);
        project();
      }
      node.setAttribute("aria-hidden", "true");
      node.setAttribute("data-html2canvas-ignore", "");
      node.className = "ink-motion-layer";
      Object.assign(node.style, {
        position: "absolute", left: -x / zoom + "px", top: -y / zoom + "px",
        width: width / zoom + "px", height: height / zoom + "px",
        pointerEvents: "none", willChange: "transform", zIndex: getComputedStyle(canvas).zIndex,
      });
      const state = active = { node, front: order === 2 };
      pending.then(image => {
        if (state !== active || !canvas.parentElement) return image.close();
        try {
          bitmap.transferFromImageBitmap(image);
        } finally {
          image.close();
        }
        // 只在宿主准备提交下一帧时插入，防止主画布和预览同时显示笔迹。
        state.ready = true;
        schedule();
      }).catch(() => { if (state === active) reset(); });
    },
    /** 主画布只显示未移动对象。SDK 仍同步 Rust 偏移，选择与命中始终使用最新位置。 */
    attach() {
      if (!active?.ready || active.attached || !canvas.parentElement) return;
      // 单笔拖动时宿主会将其临时置顶，整组选区通常位于设备下面。保留原先的叠放顺序。
      if (active.front) canvas.after(active.node);
      else canvas.before(active.node);
      active.attached = true;
      gpu.ink_pass(2, []);
    },
    /** 世界坐标层和预览共用原点，直接提交绝对位移。 */
    shift(x, y) {
      if (active) active.node.style.transform = "translate(" + x + "px," + y + "px)";
      return active?.attached === true;
    },
  };
}
