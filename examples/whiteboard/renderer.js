class Atlas {
  constructor(limits) {
    this.size = limits.page_size();
    this.pages = Array.from({ length: limits.pages() }, (_, index) => this.fresh(index));
    this.cache = new WeakMap();
    this.pending = new Map();
    this.staging = document.createElement("canvas");
    this.capacity = this.size * 4;
  }
  fresh(index) {
    return { index, rows: [], bottom: 0, used: -1 };
  }

  put(canvas, tick) {
    const cached = this.cache.get(canvas);
    if (cached && this.pages[cached.page.index] === cached.page) {
      cached.page.used = tick;
      return cached;
    }
    const { width, height } = canvas;
    if (width > this.size || height > this.size) return null;
    let page, row;
    for (const candidate of this.pages) {
      row = candidate.rows.find(
        (r) => r.height >= height && r.height < height * 1.5 && r.x + width <= this.size,
      );
      if (row || candidate.bottom + height <= this.size) {
        page = candidate;
        break;
      }
    }
    if (!page) {
      // 一帧内不能覆盖已排队的实例。空间不足时由完整的原版绘制循环重画。
      const oldest = this.pages.reduce((a, b) => (a.used <= b.used ? a : b));
      if (oldest.used === tick) return null;
      this.pending.delete(oldest);
      page = this.pages[oldest.index] = this.fresh(oldest.index);
    }
    if (!row) {
      row = { x: 0, y: page.bottom, height };
      page.rows.push(row);
      page.bottom += height;
    }
    const tile = { page, x: row.x, y: row.y };
    row.x += width;
    page.used = tick;
    if (!this.pending.has(page)) this.pending.set(page, []);
    this.pending.get(page).push({ canvas, tile });
    this.cache.set(canvas, tile);
    return tile;
  }

  copy(canvas, x, y, page) {
    this.gpu.upload(canvas, x, y, page);
    this.uploads++;
    this.bytes += canvas.width * canvas.height * 4;
  }

  flush() {
    try {
      if (this.pending.size) {
        const pages = [...this.pending.keys()];
        this.capacity = this.gpu.reserve(
          Math.max(...pages.map((p) => p.bottom)),
          1 + Math.max(...pages.map((p) => p.index)),
        );
      }
      for (const [page, batch] of this.pending) {
        if (batch.length < 6) {
          for (const { canvas, tile } of batch) this.copy(canvas, tile.x, tile.y, page.index);
          continue;
        }
        // 同一页可能有更早的缓存。只合并本次连续分配的行段，避免用透明像素覆盖旧图形。
        const rows = new Map();
        for (const { canvas, tile } of batch) {
          let row = rows.get(tile.y);
          if (!row) {
            row = { x: tile.x, y: tile.y, right: 0, bottom: 0, items: [] };
            rows.set(tile.y, row);
          }
          row.right = Math.max(row.right, tile.x + canvas.width);
          row.bottom = Math.max(row.bottom, tile.y + canvas.height);
          row.items.push({ canvas, tile });
        }
        const regions = [];
        for (const row of [...rows.values()].sort((a, b) => a.y - b.y)) {
          const last = regions.at(-1);
          if (last && last.x === 0 && row.x === 0) {
            last.bottom = row.bottom;
            last.right = Math.max(last.right, row.right);
            last.items.push(...row.items);
          } else regions.push(row);
        }
        for (const { x, y, right, bottom, items } of regions) {
          const stage = this.staging;
          stage.width = right - x;
          stage.height = bottom - y;
          const ctx = stage.getContext("2d");
          for (const { canvas, tile } of items) ctx.drawImage(canvas, tile.x - x, tile.y - y);
          this.copy(stage, x, y, page.index);
        }
      }
    } catch (error) {
      this.cache = new WeakMap();
      throw error;
    } finally {
      this.pending.clear();
    }
  }
}

export async function createLayer(updateStatus) {
  const { canvas, ready, limits, error, wasmMs } = await window.flowEngine;
  if (error) throw error;
  canvas.className = "flow-surface";
  canvas.style.cssText = "position:absolute;top:0;left:0;pointer-events:none";
  canvas.setAttribute("aria-hidden", "true");
  let gpu, pending;
  const atlas = new Atlas(limits);
  const shapes = new Map();
  let instances = new Float32Array(18 * 512);
  let context, state, dpr, offset, frame, radius, skip, overflow;
  const camera = new Float32Array(4);
  const stats = {
    wasmMs,
    gpuMs: 0,
    frames: 0,
    fallbacks: 0,
    sprites: 0,
    uploads: 0,
    textureBytes: 0,
    instanceBytes: 0,
  };
  return {
    stats,
    async connect() {
      const result = await ready;
      const latest = pending;
      pending = null;
      if (result.error) {
        console.warn("WebGPU 设备不可用", result.error);
        window.__flow = undefined;
        updateStatus("fallback");
        latest?.();
        return;
      }
      stats.gpuMs = result.gpuMs;
      gpu = atlas.gpu = result.gpu;
      latest?.();
    },
    // 限于无绑定的基础形状。只复用栅格，不共享可编辑元素的身份、位置和角度。
    raster(element, map, zoom, config, app, generate) {
      const e = element;
      if (
        !context ||
        e.frameId ||
        e.boundElements?.length ||
        e.link ||
        e.roughness !== 0 ||
        !["rectangle", "ellipse", "diamond"].includes(e.type) ||
        Math.max(e.width, e.height) * zoom.value * dpr > 160
      )
        return;
      const key = JSON.stringify([
        e.type,
        e.width,
        e.height,
        e.seed,
        e.roundness,
        e.strokeColor,
        e.strokeWidth,
        e.strokeStyle,
        e.backgroundColor,
        e.fillStyle,
        e.opacity,
        app.theme,
        dpr,
        zoom.value,
      ]);
      const cached = shapes.get(key);
      if (cached) return { ...cached, element: e, angle: e.angle };
      const fresh = generate(e, map, zoom, config, app);
      if (fresh) {
        if (shapes.size >= 128) shapes.delete(shapes.keys().next().value);
        shapes.set(key, fresh);
      }
      return fresh;
    },
    begin(ctx, app, scale, redraw) {
      if (skip || !ctx.canvas.isConnected) return;
      // 设备建立期间合并初始化、字体加载和视口变化引发的重绘。
      if (!gpu) {
        pending = redraw;
        return true;
      }
      context = ctx;
      state = app;
      dpr = scale;
      offset = atlas.uploads = atlas.bytes = 0;
      overflow = false;
      stats.frames++;
    },
    clip(ctx, element, r) {
      if (ctx !== context) return;
      frame = element;
      radius = r;
    },
    sprite(entry, ctx, left, top, right, bottom, padding, bound, flip) {
      if (ctx !== context) return false;
      if (overflow) return true;
      const source = bound ? entry.boundTextCanvas : entry.canvas;
      if (!source.width || !source.height) return true;
      let tile;
      try {
        tile = atlas.put(source, stats.frames);
      } catch (e) {
        console.warn("WebGPU 纹理上传失败", e);
      }
      if (!tile) {
        overflow = true;
        return true;
      }
      const elem = entry.element;
      const unit = 1 / (entry.scale * dpr);
      const cx = (left + right) / 2,
        cy = (top + bottom) / 2;
      const x = left - padding / dpr - cx - ((source.width - entry.canvas.width) * unit) / 2;
      const y = top - padding / dpr - cy - ((source.height - entry.canvas.height) * unit) / 2;
      const angle = bound ? 0 : elem.angle;
      const sx = !bound && flip ? elem.scale[0] : 1;
      const sy = !bound && flip ? elem.scale[1] : 1;
      const cos = Math.cos(angle),
        sin = Math.sin(angle);
      const w = source.width * unit * sx,
        h = source.height * unit * sy;
      if (offset + 18 > instances.length) {
        const next = new Float32Array(instances.length * 2);
        next.set(instances);
        instances = next;
      }
      // 与 sprites.wgsl 的实例布局一致。锚点和两个轴使用世界坐标，纹理范围使用像素。
      const v = instances;
      v[offset++] = cx + cos * sx * x - sin * sy * y;
      v[offset++] = cy + sin * sx * x + cos * sy * y;
      v[offset++] = w * cos;
      v[offset++] = w * sin;
      v[offset++] = -h * sin;
      v[offset++] = h * cos;
      v[offset++] = tile.x;
      v[offset++] = tile.y;
      v[offset++] = source.width;
      v[offset++] = source.height;
      v[offset++] = tile.page.index;
      v[offset++] = ctx.globalAlpha;
      v[offset++] = frame ? frame.x : 0;
      v[offset++] = frame ? frame.y : 0;
      v[offset++] = frame ? frame.x + frame.width : 0;
      v[offset++] = frame ? frame.y + frame.height : 0;
      v[offset++] = ctx.imageSmoothingEnabled ? 1 : 0;
      v[offset++] = frame ? radius : -1;
      return true;
    },
    end(ctx, redraw) {
      if (skip) {
        skip = false;
        return false;
      }
      if (ctx !== context) return false;
      context = null;
      this.present(ctx.canvas, redraw);
    },
    present(base, redraw) {
      if (!base.isConnected) return;
      try {
        atlas.flush();
      } catch (error) {
        overflow = true;
        console.warn("白板图集上传失败", error);
      }
      if (!overflow && base.width && base.height) {
        try {
          if (base.nextSibling !== canvas) base.after(canvas);
          if (base.width !== canvas.width) canvas.width = base.width;
          if (base.height !== canvas.height) canvas.height = base.height;
          canvas.style.width = base.style.width || base.width / dpr + "px";
          canvas.style.height = base.style.height || base.height / dpr + "px";
          camera.set([state.scrollX, state.scrollY, state.zoom.value, dpr]);
          stats.instanceBytes = gpu.draw(base.width, base.height, camera, instances.subarray(0, offset));
          stats.sprites = offset / 18;
          stats.capacity = atlas.capacity;
          if (stats.sprites && !stats.firstSubmit) stats.firstSubmit = performance.now();
          stats.uploads = atlas.uploads;
          stats.textureBytes = atlas.bytes;
          canvas.hidden = false;
          updateStatus("flow");
          return false;
        } catch (error) {
          console.warn("WebGPU 提交失败", error);
        }
      }
      canvas.hidden = true;
      stats.fallbacks++;
      stats.sprites = 0;
      updateStatus("fallback");
      skip = true;
      redraw();
    },
  };
}
