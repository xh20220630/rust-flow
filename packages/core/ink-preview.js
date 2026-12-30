import { inkStyle } from "./ink.js";

// 参考 examples/whiteboard 的静态画面与交互层分离。按物理像素分块扩容，避免每加一个点都调整交换链。
const INITIAL_WIDTH = 256, INITIAL_HEIGHT = 192;
const EMPTY = new Float64Array(0);

/**
 * 沿每根轴按需扩容。优先平移已有表面，只有跨度超出容量才重新配置交换链。
 * 原点与主画布按整数物理像素对齐，避免跨过边界时纹理轻微跳动。
 */
function fitAxis(min, max, limit, initial, last) {
  const start = Math.max(0, Math.floor(min)), end = Math.min(limit, Math.ceil(max));
  if (start >= end) return [0, 0];
  let size = last?.[1] || initial;
  while (size < end - start) size *= 2;
  size = Math.min(size, limit);
  const old = last?.[0];
  if (old != null && old + size <= limit && old <= start && old + size >= end) return [old, size];
  const origin = Math.floor((start + end - size) / 2);
  return [Math.max(0, Math.min(limit - size, origin)), size];
}

/** 一个编辑器懒加载一个透明的 GPU 表面，反复落笔复用同一设备和缓冲。父容器使用世界坐标。 */
export function inkPreview(canvas, open, renderer, scene) {
  let surface, node, pending, view, stroke, disposed = false, retiring = false;
  const fallbackKey = {};

  /** 只在使用画笔的编辑器中预热。异步初始化完成前关闭页面也必须释放新表面。 */
  function prepareInk() {
    if (disposed || !open) return Promise.resolve(false);
    if (!pending) {
      node = canvas.ownerDocument.createElement("canvas");
      node.className = "ink-preview-layer";
      node.setAttribute("data-html2canvas-ignore", "");
      node.setAttribute("aria-hidden", "true");
      Object.assign(node.style, { position: "absolute", pointerEvents: "none", transformOrigin: "0 0" });
      pending = open(node, renderer).then(device => {
        if (disposed) { device.free(); return false; }
        // 将首次配置放到工具激活期间。只提交空透明表面，未按下画笔时不挂入文档。
        node.width = INITIAL_WIDTH;
        node.height = INITIAL_HEIGHT;
        try {
          device.ink_present(node.width, node.height, new Float32Array([0, 0, 1, 1]));
        } catch (error) {
          device.free();
          throw error;
        }
        surface = device;
        return true;
      }).catch(() => false);
    }
    return pending;
  }

  /** 只提交笔迹外框和主画布覆盖区的交集。保留原像素密度，反向设置 CSS 倍率让预览和落笔对齐。 */
  function present() {
    const { x, y, width, height, zoom, dpr } = view;
    const { left, top, right, bottom, padding } = stroke;
    const [l, w] = stroke.horizontal = fitAxis((left * zoom + x - padding) * dpr,
      (right * zoom + x + padding) * dpr, Math.round(width * dpr), INITIAL_WIDTH, stroke.horizontal);
    const [t, h] = stroke.vertical = fitAxis((top * zoom + y - padding) * dpr,
      (bottom * zoom + y + padding) * dpr, Math.round(height * dpr), INITIAL_HEIGHT, stroke.vertical);
    if (w <= 0 || h <= 0) return node.remove();
    const ox = x - l / dpr, oy = y - t / dpr;
    if (node.width !== w) node.width = w;
    if (node.height !== h) node.height = h;
    const camera = new Float32Array([ox, oy, zoom, dpr]);
    if (!surface.ink_present(w, h, camera)) return;
    // 笔迹区域未扩张时不写样式，也不触发宿主重新测量。
    const placement = [w, h, ox, oy, zoom, dpr].join(",");
    if (stroke.placement !== placement) {
      stroke.placement = placement;
      Object.assign(node.style, {
        left: -ox / zoom + "px", top: -oy / zoom + "px",
        width: w / dpr / zoom + "px", height: h / dpr / zoom + "px",
      });
    }
    if (!node.parentElement) {
      node.style.zIndex = canvas.ownerDocument.defaultView?.getComputedStyle(canvas).zIndex || "auto";
      canvas.after(node);
    }
  }

  /** 按下时传样式，后续仅传本帧新增的世界坐标。预热未完成时使用主场景相同的 WASM 笔刷。 */
  function appendInk(points, style, requestDraw) {
    if (disposed) throw new Error("画布场景已销毁");
    const xy = points instanceof Float64Array ? points : new Float64Array(points);
    if (!xy.length || xy.length % 2 || !xy.every(Number.isFinite)) throw new RangeError("需要成对的笔迹坐标");
    if (style) {
      endInk();
      prepareInk();
      stroke = { style, requestDraw, settings: inkStyle(style), left: Infinity, top: Infinity,
        right: -Infinity, bottom: -Infinity, padding: 6 + (style.weight ?? 2), queued: [] };
    }
    if (!stroke) throw new Error("请先指定预览笔刷");
    for (let i = 0; i < xy.length; i += 2) {
      stroke.left = Math.min(stroke.left, xy[i]);
      stroke.top = Math.min(stroke.top, xy[i + 1]);
      stroke.right = Math.max(stroke.right, xy[i]);
      stroke.bottom = Math.max(stroke.bottom, xy[i + 1]);
    }
    if (!surface || !view || !canvas.parentElement) {
      for (const value of xy) stroke.queued.push(value);
      scene.setInk(fallbackKey, 2147483647, stroke.queued, { ...stroke.style, interactive: false });
      stroke.requestDraw?.();
      return;
    }
    if (stroke.queued.length) {
      // 冷启动时只交接一次。撤下主场景的临时图元，后续不会再提交任何历史点。
      surface.ink_append(new Float64Array(stroke.queued), stroke.settings);
      stroke.settings = EMPTY;
      stroke.queued.length = 0;
      scene.remove(fallbackKey);
      stroke.requestDraw?.();
    }
    surface.ink_append(xy, stroke.settings);
    stroke.settings = EMPTY;
    present();
  }

  /** 取消立即移除。正常松手等到主画布提交首帧再交接，避免临时笔迹和正式记录之间闪白。 */
  function endInk(afterDraw = false) {
    if (stroke?.queued.length) {
      scene.remove(fallbackKey);
      stroke.requestDraw?.();
    }
    stroke = undefined;
    retiring = afterDraw && !!node?.parentElement;
    if (!retiring) node?.remove();
  }

  return {
    prepareInk, appendInk, endInk,
    /** 主相机单独变化时重投影，无需重新采样。 */
    camera(next) {
      const changed = !view || Object.keys(next).some(key => view[key] !== next[key]);
      view = next;
      if (retiring) endInk();
      else if (changed && surface && stroke && !stroke.queued.length) present();
    },
    /** 清理包括正在预热的 GPU 资源。 */
    destroy() {
      disposed = true;
      endInk();
      surface?.free();
      surface = undefined;
    },
  };
}
