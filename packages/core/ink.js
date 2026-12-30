const modes = new Map([["realistic", 0], ["marker", 1], ["handdrawn", 2]]);

/** 实时交互表面和静态画布复用同一套笔刷参数和编码。 */
export function inkStyle({ color, weight = 2, dash = [], brush = "realistic", seed = -1 }) {
  if (!modes.has(brush)) throw new TypeError("未知的笔迹样式");
  return new Float64Array([...color, weight, dash[0] ?? 0, dash[1] ?? 0, modes.get(brush), seed]);
}

/** 笔迹绑定只做参数和业务键转换。Rust 保存原始弧长、已经裁断的中心线、空间索引和 GPU 实例。 */
export function bindInk(gpu, slots, slot, keys, motion) {
  /** 采样点是扁平的局部坐标对，不对长折线展开 JS 对象。 */
  function points(input) {
    if (input.length < 2 || input.length % 2) throw new RangeError("需要成对的笔迹坐标");
    return input instanceof Float64Array ? input : new Float64Array(input);
  }
  return {
    /** 上传一笔或替换同一键的显示与交互数据，缺口为原始弧长的百万分比区间。 */
    setInk(key, layer, xy, { x = 0, y = 0, width = 1, height = 1, viewWidth = width, viewHeight = height,
      rotation = 0, cuts = [], interactive = true, ...paint }) {
      const line = points(xy);
      const style = new Float64Array([x, y, width, height, viewWidth, viewHeight, rotation, ...inkStyle(paint), Number(interactive)]);
      const id = slot(key, layer, true);
      motion.reset();
      gpu.ink_set(layer, id, line, new Uint32Array(cuts), style);
      keys.set(id, key);
    },
    /** 返回最上层的业务键，命中半径为世界坐标单位。 */
    hitInk(x, y, radius = 6) {
      return keys.get(gpu.ink_hit(x, y, radius)) ?? null;
    },
    /** 覆盖阈值使用百分数。整笔选入与边缘精确求交均由 WASM 完成。 */
    queryInk({ left, top, right, bottom }, percent = 20) {
      return Array.from(gpu.ink_query(new Float32Array([left, top, right, bottom]), percent), id => keys.get(id));
    },
    /** 按屏幕直径扫擦，返回这一帧产生的区间。宿主可预览、合并至历史或取消，不提前删除原件。 */
    eraseInk(xy, diameter, zoom) {
      const line = points(xy);
      const rows = gpu.ink_erase(line.length === 2 ? new Float64Array([...line, ...line]) : line, diameter, zoom);
      const hits = new Map();
      for (let i = 0; i < rows.length; i += 3) {
        const key = keys.get(rows[i]);
        if (!hits.has(key)) hits.set(key, []);
        hits.get(key).push([rows[i + 1], rows[i + 2]]);
      }
      return hits;
    },
    /** 对象擦除一次提交一帧轨迹，保留空白采样点供宿主处理同位置的其他对象。 */
    eraseInkObjects(xy, zoom) {
      const rows = gpu.ink_objects(points(xy), zoom);
      const samples = [];
      for (let i = 0; i < rows.length; i += 3) {
        samples.push({ x: rows[i], y: rows[i + 1], key: keys.get(rows[i + 2]) ?? null });
      }
      return samples;
    },
    /** 选择一组共用位移的笔迹。传空集合结束，恢复已提交坐标。 */
    groupInk(items, outline = [], schedule) {
      motion.reset();
      const ids = Uint32Array.from(items, key => slots.get(key)?.id ?? 0);
      gpu.ink_group(ids, new Float32Array(outline));
      if (ids.length) motion.start(schedule);
      // 首次提交与普通重绘共用宿主的帧队列，避免在指针事件内同步绘制主画布。
      schedule?.();
    },
    /** 相对按下起点的绝对位移，同时作用于投影、命中和擦除查询。 */
    shiftInk(x, y) {
      if (!Number.isFinite(x) || !Number.isFinite(y)) throw new RangeError("无效的笔迹位移");
      gpu.ink_shift(x, y);
      // 已挂载独立合成层时，宿主可以跳过这一帧的静态画布和控件布局。
      return motion.shift(x, y);
    },
  };
}
