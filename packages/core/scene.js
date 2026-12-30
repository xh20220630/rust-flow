import { bindTopology } from "./topology.js";
import { bindInk } from "./ink.js";
import { inkLayer } from "./ink-layer.js";
import { inkPreview } from "./ink-preview.js";

// 与 Rust SpriteLayer 的页尺寸一致。每个图集矩形留一圈透明像素防止线性采样串色。
const SIZE = 2048, PAGES = 6, BORDER = 4;

/** 分行放置图片和字形。仅把发生变化的行上传给 GPU，帧内的多次写入合并提交。 */
function makeAtlas(doc, gpu) {
  const pages = [], scratch = [], cache = new Map();
  /** 按近似高度分组，避免一枚高图标占用整行文字的高度。 */
  function reserve(w, h) {
    const height = Math.ceil(h / 8) * 8;
    for (let page = 0; page < PAGES; page++) {
      if (!pages[page]) {
        const canvas = doc.createElement("canvas");
        canvas.width = canvas.height = SIZE;
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        if (!ctx) throw new Error("无法创建字形图集");
        pages.push({ canvas, ctx, rows: [], used: 0, top: SIZE, bottom: 0 });
      }
      const sheet = pages[page];
      let row = sheet.rows.find(r => r.height === height && r.x + w <= SIZE);
      if (!row && sheet.used + height <= SIZE) {
        row = { x: 0, y: sheet.used, height };
        sheet.used += height;
        sheet.rows.push(row);
      }
      if (!row) continue;
      const x = row.x, y = row.y;
      row.x += w;
      sheet.top = Math.min(sheet.top, y);
      sheet.bottom = Math.max(sheet.bottom, y + h);
      return { page, x: x + BORDER, y: y + BORDER };
    }
    throw new RangeError("画布图集已满，请释放不再使用的图块或降低栅格倍率");
  }
  /** 只读取 CPU 离屏缓存的新增行。分块限制桥接时单次 WASM 暂存空间，避免按整页增长。 */
  function upload(ctx, page, level, top, bottom) {
    for (let y = top; y < bottom; y += 256) {
      const end = Math.min(y + 256, bottom);
      const { data } = ctx.getImageData(0, y, SIZE >> level, end - y);
      gpu.upload(data, page, level, y, end);
    }
  }
  return {
    /** paint 仅在纹理键发生变化时执行。宿主用 CSS 像素绘制，内部处理采样倍率。 */
    texture(key, width, height, paint, density = 2) {
      if (cache.has(key)) return cache.get(key);
      if (![width, height, density].every(n => Number.isFinite(n) && n > 0)) throw new RangeError("无效的图块尺寸");
      const ratio = Math.min(density, (SIZE - BORDER * 2) / Math.max(width, height));
      const w = Math.ceil(width * ratio), h = Math.ceil(height * ratio);
      const { page, x, y } = reserve(w + BORDER * 2, h + BORDER * 2);
      const ctx = pages[page].ctx;
      ctx.save();
      try {
        ctx.translate(x, y);
        ctx.scale(w / width, h / height);
        ctx.beginPath();
        ctx.rect(0, 0, width, height);
        ctx.clip();
        paint(ctx);
      } finally {
        ctx.restore();
      }
      const tile = Object.freeze({ x, y, w, h, page, width, height });
      cache.set(key, tile);
      return tile;
    },
    /** 须在同帧 draw 前调用，避免图元抢先引用未上传的纹理。 */
    flush() {
      pages.forEach((sheet, i) => {
        if (!sheet.bottom) return;
        // 仅更新与新图块相交的行。每次缩小一半，避免大倍率缩放时直接丢掉细小字形。
        const top = sheet.top & ~7, bottom = Math.ceil(sheet.bottom / 8) * 8;
        let source = sheet.canvas;
        upload(sheet.ctx, i, 0, top, bottom);
        for (let level = 1; level < 4; level++) {
          const size = SIZE >> level;
          if (!scratch[level]) {
            const small = doc.createElement("canvas");
            small.width = small.height = size;
            scratch[level] = small.getContext("2d", { willReadFrequently: true });
          }
          const ctx = scratch[level], y = top >> level, h = (bottom - top) >> level;
          ctx.clearRect(0, y, size, h);
          ctx.drawImage(source, 0, 2*y, 2*size, 2*h, 0, y, size, h);
          source = ctx.canvas;
          upload(ctx, i, level, y, y + h);
        }
        sheet.top = SIZE;
        sheet.bottom = 0;
      });
    },
    /** 丢弃 CPU 缓存，所有关联的实例须由宿主重建。 */
    clear() {
      cache.clear();
      for (const { canvas } of pages) canvas.width = canvas.height = 0;
      pages.length = scratch.length = 0;
    },
  };
}

/** 两个 GPU 后端共用相同的图集和拓扑接口。画布属性记录实际创建的后端。 */
export function bindScene(canvas, gpu, signal, renderer = "webgpu", openPreview) {
  const atlas = makeAtlas(canvas.ownerDocument, gpu);
  const slots = new Map();
  const inkKeys = new Map();
  const motion = inkLayer(canvas, gpu);
  let next = 0, disposed = false;
  /** 更新层次时删除旧位置，避免拖动结束后留下重复图元。 */
  function slot(key, layer, ink = false) {
    if (disposed) throw new Error("画布场景已销毁");
    if (!Number.isInteger(layer) || Math.abs(layer) > 2147483647) throw new RangeError("无效的图层");
    const old = slots.get(key);
    if (old?.layer === layer && inkKeys.has(old.id) === ink) return old.id;
    if (old) {
      gpu.remove(old.layer, old.id);
      inkKeys.delete(old.id);
    }
    const id = old?.id ?? ++next;
    slots.set(key, { id, layer });
    return id;
  }
  /** 卸载、取消初始化和释放画布都经过相同的幂等清理。 */
  function destroy() {
    if (disposed) return;
    disposed = true;
    preview.destroy();
    motion.reset();
    signal?.removeEventListener("abort", destroy);
    slots.clear();
    inkKeys.clear();
    atlas.clear();
    gpu.free();
  }
  signal?.addEventListener("abort", destroy, { once: true });
  canvas.dataset.renderer = renderer;
  const scene = {
    ...bindTopology(gpu, slots),
    ...bindInk(gpu, slots, slot, inkKeys, motion),
    canvas, renderer, destroy,
    /** 浏览器负责离屏栅格化字体，屏幕合成和相机投影与图片共用图集。 */
    drawText(key, layer, text, { font, color, width, height, density = 2, ...placement }) {
      const tile = atlas.texture(JSON.stringify(["sdk-text", font, color, text, width, height, density]), width, height, ctx => {
        ctx.font = font;
        ctx.fillStyle = color;
        ctx.textBaseline = "middle";
        ctx.fillText(text, 0, height / 2);
      }, density);
      this.sprite(key, layer, tile, placement);
    },
    /** 交换链图像仅在当前任务内有效。同步拷出独立副本后才允许异步编码或还原相机。 */
    exportImage(view) {
      motion.reset();
      gpu.invalidate_frame();
      if (!this.draw({ ...view, interacting: false })) throw new Error("暂时无法导出画布");
      const copy = canvas.ownerDocument.createElement("canvas");
      copy.width = canvas.width;
      copy.height = canvas.height;
      copy.getContext("2d").drawImage(canvas, 0, 0);
      return copy;
    },
    texture: atlas.texture,
    /** 从左上角和两个方向向量定位图块。未传向量时保持原始宽高。 */
    sprite(key, layer, tile, { x, y, dx = [tile.width, 0], dy = [0, tile.height], opacity = 1 }) {
      gpu.sprite(layer, slot(key, layer), new Float32Array([
        x, y, ...dx, ...dy, tile.x, tile.y, tile.w, tile.h, tile.page, opacity, 0, 0, 0, 0, 2, -1,
      ]));
    },
    /** 缩略图等纯色图层共用实例缓冲，无需创建逐设备图块。 */
    rectangles(key, layer, rows, { fill, stroke, width = 0.5 }) {
      gpu.rectangles(layer, slot(key, layer), rows, new Float32Array([...fill, ...stroke, width]));
    },
    /** 直线与三次曲线共享路径。颜色使用 0～1 的 RGBA，距离以世界坐标表示。 */
    path(key, layer, segments, { color, width, dash = [] }) {
      const points = new Float32Array(segments.length * 8);
      segments.forEach(({ start, end, control1 = start, control2 = end }, index) => {
        points.set([start.x, start.y, control1.x, control1.y, control2.x, control2.y, end.x, end.y], index * 8);
      });
      gpu.path(layer, slot(key, layer), points, new Float32Array([...color, width, dash[0] ?? 0, dash[1] ?? 0]));
    },
    /** 删除实例，纹理仍可被其他图元复用。 */
    remove(key) {
      const item = slots.get(key);
      if (!item) return;
      if (inkKeys.has(item.id)) motion.reset();
      gpu.remove(item.layer, item.id);
      inkKeys.delete(item.id);
      slots.delete(key);
    },
    /** 重建字形图集时可保留不依赖纹理的笔迹和正在进行的平移。默认清空所有图元。 */
    clear({ keepInk = false } = {}) {
      if (!keepInk) preview.endInk();
      if (!keepInk) motion.reset();
      for (const [key, { id, layer }] of slots) {
        if (keepInk && inkKeys.has(id)) continue;
        gpu.remove(layer, id);
        slots.delete(key);
        inkKeys.delete(id);
      }
      atlas.clear();
    },
    /** 使用视口 CSS 尺寸和像素比提交画面。暂时拿不到表面时返回 null，宿主可在下一帧重试。 */
    draw({ width, height, x, y, zoom, dpr = 1, interacting = false }) {
      if (disposed) throw new Error("画布场景已销毁");
      const w = Math.round(width * dpr), h = Math.round(height * dpr);
      if (![w, h, zoom, dpr].every(n => Number.isFinite(n) && n > 0) || Math.max(w, h) > 8192) {
        throw new RangeError("无效的画布尺寸或倍率");
      }
      // 表面配置仍是前一帧的尺寸。窗口大小改变时用主场景投影，避免截取不完整的选区。
      if (canvas.width !== w || canvas.height !== h) motion.reset();
      if (canvas.width !== w) canvas.width = w;
      if (canvas.height !== h) canvas.height = h;
      atlas.flush();
      const view = { width, height, x, y, zoom, dpr };
      const camera = new Float32Array([x, y, zoom, dpr]);
      motion.beforeDraw(view, camera);
      const geometryBytes = gpu.draw(w, h, camera, interacting);
      if (geometryBytes >= 0) preview.camera(view);
      return geometryBytes < 0 ? null : { geometryBytes, instances: gpu.instances() };
    },
  };
  const preview = inkPreview(canvas, openPreview, renderer, scene);
  const { prepareInk, appendInk, endInk } = preview;
  return Object.assign(scene, { prepareInk, appendInk, endInk });
}
