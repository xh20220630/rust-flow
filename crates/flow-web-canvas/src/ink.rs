//! 自由笔迹。每次修改只展开该笔的可见段。手绘样式只影响 GPU 图元，命中、框选和擦除
//! 均使用去掉缺口的原始中心线。弧长在局部坐标中计算，避免缩放、变形或旋转使历史缺口漂移。
mod brush;
mod preview;
use crate::topology::{Index, Rect};
pub(crate) use preview::Preview;
use std::collections::{HashMap, HashSet};

const UNIT: f64 = 1_000_000.;
type Range = (f64, f64);

#[derive(Clone, Copy, Debug)]
struct Point {
    x: f64,
    y: f64,
    s: f64,
}

impl Point {
    /// s 为原笔迹弧长，几何变换不能改变这个值。
    fn lerp(self, b: Self, k: f64) -> Self {
        Self {
            x: self.x + (b.x - self.x) * k,
            y: self.y + (b.y - self.y) * k,
            s: self.s + (b.s - self.s) * k,
        }
    }
    fn distance(self, b: Self) -> f64 {
        (self.x - b.x).hypot(self.y - b.y)
    }
}

/// 正式笔迹和低延迟预览共享同一条着色器路径。弧长按世界单位累计，宽度和虚线以屏幕像素计。
#[derive(Clone, Copy)]
struct Pen {
    color: [f64; 4],
    width: f64,
    dash: f64,
    gap: f64,
}

impl Pen {
    /// 页号 -1.25 表示圆头笔迹，第 17 列保留给选区平移。
    fn segment(self, a: Point, b: Point, arc: f64) -> [f32; 18] {
        let [r, g, b_channel, alpha] = self.color;
        [
            a.x,
            a.y,
            b.x - a.x,
            b.y - a.y,
            self.width,
            arc,
            self.dash,
            self.gap,
            0.,
            0.,
            -1.25,
            0.,
            r,
            g,
            b_channel,
            alpha,
            0.,
            -1.,
        ]
        .map(|v| v as f32)
    }
}

/// 仅保留命中所需的折线。GPU 实例由场景按层常驻，不随相机变动重复细分。
pub(crate) struct Stroke {
    pub layer: i32,
    pub corners: [[f32; 2]; 4],
    pub bounds: Rect,
    runs: Vec<Vec<Point>>,
    width: f64,
    pub interactive: bool,
    visible: bool,
}

impl Stroke {
    /// 同时建立局部弧长、旋转后的交互模型和紧凑的线段实例。校验失败不修改已提交场景。
    pub fn build(
        layer: i32,
        xy: &[f64],
        cuts: &[u32],
        options: &[f64],
    ) -> Result<(Self, Vec<f32>), &'static str> {
        let &[
            left,
            top,
            w,
            h,
            vw,
            vh,
            angle,
            r,
            g,
            b,
            alpha,
            width,
            dash,
            gap,
            mode,
            seed,
            active,
        ] = options
        else {
            return Err("笔迹样式缺失");
        };
        if xy.len() < 2
            || !xy.len().is_multiple_of(2)
            || !cuts.len().is_multiple_of(2)
            || !xy
                .iter()
                .chain(options)
                .all(|v| v.is_finite() && v.abs() <= 1e12)
            || [w, h, vw, vh, width].iter().any(|v| *v <= 0.)
            || dash < 0.
            || gap < 0.
            || ![0., 1., 2.].contains(&mode)
            || cuts
                .as_chunks::<2>()
                .0
                .iter()
                .any(|c| c[0] >= c[1] || c[1] > UNIT as u32)
        {
            return Err("无效的笔迹坐标、尺寸或擦除区间");
        }
        let (sin, cos) = angle.to_radians().sin_cos();
        let world = |p: Point| {
            let dx = (p.x / vw - 0.5) * w;
            let dy = (p.y / vh - 0.5) * h;
            Point {
                x: left + w * 0.5 + dx * cos - dy * sin,
                y: top + h * 0.5 + dx * sin + dy * cos,
                s: p.s,
            }
        };
        let corners = [[0., 0.], [vw, 0.], [vw, vh], [0., vh]].map(|[x, y]| {
            let p = world(Point { x, y, s: 0. });
            [p.x as f32, p.y as f32]
        });
        let mut bounds = Rect([
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ]);
        for [x, y] in corners {
            let [a, b, c, d] = bounds.0;
            bounds = Rect([a.min(x), b.min(y), c.max(x), d.max(y)]);
        }
        let mut line: Vec<Point> = Vec::with_capacity(xy.len() / 2);
        let mut length = 0.;
        for pair in xy.as_chunks::<2>().0 {
            let mut p = Point {
                x: pair[0],
                y: pair[1],
                s: 0.,
            };
            if let Some(last) = line.last() {
                let delta = p.distance(*last);
                if delta == 0. {
                    continue;
                }
                length += delta;
                p.s = length;
            }
            line.push(p);
        }
        // 零长度点按是一个圆点，也可被一次完整擦除。
        if line.len() == 1 {
            length = 1.;
            line.push(Point {
                s: length,
                ..line[0]
            });
        }
        let mut runs = split(&line, length, cuts);
        let mut data = Vec::new();
        if alpha > 0. {
            let paint = brush::Brush::new(mode as u8, seed, xy, length, dash + gap > 0.);
            for run in &runs {
                paint.draw(run, |points, weight, opacity| {
                    let mut arc = 0.;
                    let mut a = world(points[0]);
                    for &p in &points[1..] {
                        let next = world(p);
                        let style = Pen {
                            width: width * weight,
                            dash,
                            gap,
                            color: [r, g, b, alpha * opacity],
                        };
                        data.extend_from_slice(&style.segment(a, next, arc));
                        arc += a.distance(next);
                        a = next;
                    }
                });
            }
        }
        for p in runs.iter_mut().flatten() {
            *p = world(*p);
            p.s = p.s / length * UNIT;
        }
        Ok((
            Self {
                layer,
                corners,
                bounds,
                runs,
                width,
                interactive: active != 0.,
                visible: alpha > 0.,
            },
            data,
        ))
    }

    /// 正常按下沿原路径两侧各扩六个画布单位，擦除断口两端使用平头，避免命中已擦掉的部分。
    fn hit(&self, x: f64, y: f64, radius: f64) -> bool {
        let cut =
            self.runs.len() != 1 || self.runs[0][0].s > 0. || self.runs[0].last().unwrap().s < UNIT;
        self.runs.iter().any(|line| {
            line.windows(2).enumerate().any(|(i, p)| {
                let (a, b) = (p[0], p[1]);
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let u = ((x - a.x) * dx + (y - a.y) * dy) / (dx * dx + dy * dy).max(1e-24);
                if cut && ((i == 0 && u < 0.) || (i + 2 == line.len() && u > 1.)) {
                    return false;
                }
                let q = a.lerp(b, u.clamp(0., 1.));
                (q.x - x).hypot(q.y - y) <= radius
            })
        })
    }

    /// 保持外框覆盖百分比四舍五入的选择规则，再用真实的可见中心线排除空角。
    fn enclosed(&self, rect: Rect, percent: f32) -> bool {
        let [x, y, r, b] = rect.0;
        let [l, t, u, v] = self.bounds.0;
        let area = (u.min(r) - l.max(x)).max(0.) * (v.min(b) - t.max(y)).max(0.);
        if area <= 0. || (100. * area / ((u - l) * (v - t))).round() < percent {
            return false;
        }
        if x <= l && y <= t && r >= u && b >= v {
            return !self.runs.is_empty();
        }
        self.runs.iter().any(|run| {
            run.windows(2).any(|p| {
                let (a, c) = (p[0], p[1]);
                let (lo, hi) = band(a.x, c.x - a.x, x as f64, r as f64);
                let (low, high) = band(a.y, c.y - a.y, y as f64, b as f64);
                lo.max(low).max(0.) <= hi.min(high).min(1.)
            })
        })
    }
}

/// 沿弧长单向扫描已排序的缺口，插值保留首尾。跨过多个折点或同一线段上有多个缺口也不会重连。
fn split(line: &[Point], length: f64, cuts: &[u32]) -> Vec<Vec<Point>> {
    if cuts.is_empty() {
        return vec![line.to_vec()];
    }
    let mut ranges = cuts
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (c[0], c[1]))
        .collect::<Vec<_>>();
    ranges.sort_unstable();
    let mut result = Vec::new();
    let (mut i, mut start) = (1, 0_f64);
    for (from, to) in ranges.into_iter().chain([(UNIT as u32, UNIT as u32)]) {
        let end = from as f64 / UNIT * length;
        if end > start {
            while i < line.len() && line[i].s <= start {
                i += 1;
            }
            let mut run = Vec::new();
            while i < line.len() {
                let (a, b) = (line[i - 1], line[i]);
                let at = |s| a.lerp(b, (s - a.s) / (b.s - a.s));
                if run.is_empty() {
                    run.push(at(start));
                }
                if b.s >= end {
                    run.push(at(end));
                    break;
                }
                run.push(b);
                i += 1;
            }
            if run.len() > 1 {
                result.push(run);
            }
        }
        start = start.max(to as f64 / UNIT * length);
    }
    result
}

/// 求线段在给定坐标带内的参数区间，平行时返回整段或空集。
fn band(origin: f64, delta: f64, min: f64, max: f64) -> Range {
    if delta == 0. {
        return if origin >= min && origin <= max {
            (0., 1.)
        } else {
            (1., -1.)
        };
    }
    let (a, b) = ((min - origin) / delta, (max - origin) / delta);
    (a.min(b), a.max(b))
}

/// 与橡皮扫过的胶囊求交。圆端与中间矩形的并集是凸集，沿一条笔段至多产生一个连续区间。
fn sweep(a: Point, b: Point, p: Point, q: Point, r: f64) -> Option<(u32, u32)> {
    let (vx, vy) = (b.x - a.x, b.y - a.y);
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let length = dx.hypot(dy);
    let (mut lo, mut hi) = (1_f64, 0_f64);
    let mut include = |l: f64, h: f64| {
        if l < h {
            lo = lo.min(l.max(0.));
            hi = hi.max(h.min(1.));
        }
    };
    let square = vx * vx + vy * vy;
    for center in [p, q] {
        let (x, y) = (center.x - a.x, center.y - a.y);
        if square == 0. {
            if x.hypot(y) <= r {
                include(0., 1.);
            }
        } else {
            let k = (x * vx + y * vy) / square;
            let d = r * r - (x - k * vx).powi(2) - (y - k * vy).powi(2);
            if d > 0. {
                let half = (d / square).sqrt();
                include(k - half, k + half);
            }
        }
        if length == 0. {
            break;
        }
    }
    if length > 0. {
        let (ux, uy) = (dx / length, dy / length);
        let (x, y) = (a.x - p.x, a.y - p.y);
        let (l, h) = band(x * ux + y * uy, vx * ux + vy * uy, 0., length);
        let (s, t) = band(y * ux - x * uy, vy * ux - vx * uy, -r, r);
        include(l.max(s), h.min(t));
    }
    let at = |k: f64| (a.s + (b.s - a.s) * k).round() as u32;
    let range = (at(lo), at(hi));
    (range.0 < range.1).then_some(range)
}

/// 复用拓扑网格，但编号、选区和命中优先级独立于节点、连线。预览只修改统一偏移量。
#[derive(Default)]
pub(crate) struct Ink {
    pub strokes: HashMap<u32, Stroke>,
    index: Index,
    pub moving: HashSet<u32>,
    pub offset: [f32; 2],
    max_width: f64,
}

impl Ink {
    /// 隐藏预览可以参与绘制，但不可抢占正式对象的命中。
    pub fn set(&mut self, id: u32, stroke: Stroke) {
        self.index.remove(id);
        if stroke.interactive && !stroke.runs.is_empty() {
            self.index.set(id, stroke.bounds);
            self.max_width = self.max_width.max(stroke.width);
        }
        self.strokes.insert(id, stroke);
    }
    pub fn remove(&mut self, id: u32) {
        self.index.remove(id);
        self.strokes.remove(&id);
        self.moving.remove(&id);
    }
    /// 移动中分别查询固定对象和反向平移后的选区，避免逐帧重建索引。
    fn candidates(&self, rect: Rect) -> Vec<(u32, Rect)> {
        let mut out = Vec::new();
        for moving in [false, true] {
            if moving && self.moving.is_empty() {
                continue;
            }
            let [x, y, r, b] = rect.0;
            let [dx, dy] = if moving { self.offset } else { [0.; 2] };
            let local = Rect([x - dx, y - dy, r - dx, b - dy]);
            for id in self.index.query(local, 0.) {
                if self.moving.contains(&id) == moving {
                    out.push((id, local));
                }
            }
        }
        out
    }

    /// 稳定槽位决定同层的前后顺序。点选只返回最上方的一笔。
    pub fn hit(&self, x: f32, y: f32, r: f32) -> u32 {
        self.candidates(Rect([x, y, x, y]).expand(r))
            .into_iter()
            .filter_map(|(id, _)| {
                let stroke = &self.strokes[&id];
                let [dx, dy] = if self.moving.contains(&id) {
                    self.offset
                } else {
                    [0.; 2]
                };
                stroke
                    .hit((x - dx) as f64, (y - dy) as f64, r as f64)
                    .then_some((stroke.layer, id))
            })
            .max()
            .map_or(0, |(_, id)| id)
    }

    /// 只有外框相交的候选进入精确判断。返回值只包含真实命中的槽位。
    pub fn query(&self, rect: Rect, percent: f32) -> Vec<u32> {
        self.candidates(rect)
            .into_iter()
            .filter_map(|(id, local)| self.strokes[&id].enclosed(local, percent).then_some(id))
            .collect()
    }

    /// 对象橡皮按屏幕间距补点。单点代表按下，连续帧共享上个末点，避免反复命中同一处。
    /// 未命中也返回位置，宿主可在这些位置检查同层的非笔迹对象，无需重复计算轨迹。
    pub fn objects(&self, xy: &[f64], zoom: f64) -> Vec<f64> {
        let mut out = Vec::new();
        if !zoom.is_finite() || zoom <= 0. || !xy.iter().all(|v| v.is_finite()) {
            return out;
        }
        let (points, tail) = xy.as_chunks::<2>();
        if !tail.is_empty() {
            return out;
        }
        let mut sample = |[x, y]: [f64; 2]| {
            out.extend_from_slice(&[x, y, self.hit(x as f32, y as f32, 6.) as f64]);
        };
        if let [point] = points {
            sample(*point);
        }
        for pair in points.windows(2) {
            let [x, y] = pair[0];
            let (dx, dy) = (pair[1][0] - x, pair[1][1] - y);
            // 视口内每 6 CSS 像素一点。限制异常坐标产生的单段工作量。
            let steps = (dx.hypot(dy) * zoom / 6.).ceil().min(8192.) as usize;
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                sample([x + t * dx, y + t * dy]);
            }
        }
        out
    }

    /// 每帧合并所有采样段，返回 [槽位,起点,终点] 三元组。宿主确认前不破坏源数据，支持取消和回滚。
    pub fn erase(&self, xy: &[f64], diameter: f64, zoom: f64) -> Vec<u32> {
        let mut ranges = Vec::new();
        if !(zoom > 0. && diameter > 0.)
            || !xy.len().is_multiple_of(2)
            || !xy.iter().all(|v| v.is_finite())
        {
            return ranges;
        }
        let pad = ((diameter + self.max_width) / (2. * zoom)) as f32;
        let mut hits = Vec::new();
        for i in (2..xy.len()).step_by(2) {
            let (x, y, u, v) = (xy[i - 2], xy[i - 1], xy[i], xy[i + 1]);
            let area = Rect([
                x.min(u) as f32,
                y.min(v) as f32,
                x.max(u) as f32,
                y.max(v) as f32,
            ])
            .expand(pad);
            for (id, _) in self.candidates(area) {
                let stroke = &self.strokes[&id];
                if !stroke.visible {
                    continue;
                }
                let radius = (diameter + stroke.width) / (2. * zoom);
                let [dx, dy] = if self.moving.contains(&id) {
                    self.offset
                } else {
                    [0.; 2]
                };
                let p = Point {
                    x: x - dx as f64,
                    y: y - dy as f64,
                    s: 0.,
                };
                let q = Point {
                    x: u - dx as f64,
                    y: v - dy as f64,
                    s: 0.,
                };
                for line in &stroke.runs {
                    for pair in line.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        if a.x.min(b.x) > p.x.max(q.x) + radius
                            || a.x.max(b.x) < p.x.min(q.x) - radius
                            || a.y.min(b.y) > p.y.max(q.y) + radius
                            || a.y.max(b.y) < p.y.min(q.y) - radius
                        {
                            continue;
                        }
                        if let Some((start, end)) = sweep(a, b, p, q, radius) {
                            hits.push((id, start, end));
                        }
                    }
                }
            }
        }
        hits.sort_unstable();
        for (id, start, end) in hits {
            let n = ranges.len();
            if n >= 3 && ranges[n - 3] == id && ranges[n - 1] >= start {
                ranges[n - 1] = end.max(ranges[n - 1]);
            } else {
                ranges.extend([id, start, end]);
            }
        }
        ranges
    }
}

#[cfg(test)]
mod tests;
