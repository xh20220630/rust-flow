//! 自定义场景的交互模型。完整拓扑保留在 WASM，宿主只需为视口内的对象生成样式及路由。
//! 所有坐标使用画布单位，正整数槽位独立于业务 ID 和 GPU 实例编号。
use std::collections::{HashMap, HashSet};

type Id = u32;
type Point = [f32; 2];
const STEP: f32 = 256.;
const SIDES: [Point; 4] = [[-1., 0.], [0., -1.], [1., 0.], [0., 1.]];

/// 左上、右下。长连线与覆盖全图的查询不能按面积无限分配网格。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect(pub [f32; 4]);
impl Rect {
    fn extend(self, other: Self) -> Self {
        let [a, b, c, d] = self.0;
        let [x, y, r, s] = other.0;
        Self([a.min(x), b.min(y), c.max(r), d.max(s)])
    }
    pub(crate) fn expand(self, p: f32) -> Self {
        let [a, b, c, d] = self.0;
        Self([a - p, b - p, c + p, d + p])
    }
    fn overlaps(self, other: Self, ratio: f32) -> bool {
        let [a, b, c, d] = self.0;
        let [x, y, r, s] = other.0;
        let w = c.min(r) - a.max(x);
        let h = d.min(s) - b.max(y);
        w >= 0. && h >= 0. && w * h >= ratio * (c - a) * (d - b)
    }
    fn center(self) -> Point {
        let [a, b, c, d] = self.0;
        [(a + c) * 0.5, (b + d) * 0.5]
    }
    /// 超大物体或查询使用单独集合，避免数值异常导致跨越整个 i32 范围。
    fn cells(self) -> Option<impl Iterator<Item = (i32, i32)>> {
        let [a, b, c, d] = self.0.map(|v| (v / STEP).floor() as i32);
        if (1 + c as i64 - a as i64).saturating_mul(1 + d as i64 - b as i64) > 4096 {
            return None;
        }
        Some((a..=c).flat_map(move |x| (b..=d).map(move |y| (x, y))))
    }
}

/// 按可见窗口和脏区访问，删除时回收空桶，避免连续拖动留下历史坐标。
#[derive(Default)]
pub(crate) struct Index {
    boxes: HashMap<Id, Rect>,
    cells: HashMap<(i32, i32), Vec<Id>>,
    large: HashSet<Id>,
}
impl Index {
    pub(crate) fn set(&mut self, id: Id, rect: Rect) {
        if self.boxes.get(&id) == Some(&rect) {
            return;
        }
        self.remove(id);
        self.boxes.insert(id, rect);
        if let Some(cells) = rect.cells() {
            for key in cells {
                self.cells.entry(key).or_default().push(id);
            }
        } else {
            self.large.insert(id);
        }
    }
    pub(crate) fn remove(&mut self, id: Id) {
        let Some(rect) = self.boxes.remove(&id) else {
            return;
        };
        if let Some(cells) = rect.cells() {
            for key in cells {
                if let Some(row) = self.cells.get_mut(&key) {
                    row.retain(|&other| other != id);
                    if row.is_empty() {
                        self.cells.remove(&key);
                    }
                }
            }
        } else {
            self.large.remove(&id);
        }
    }
    pub(crate) fn query(&self, rect: Rect, ratio: f32) -> Vec<Id> {
        let mut hits = Vec::new();
        let visible = |id: &&Id| self.boxes[*id].overlaps(rect, ratio);
        if let Some(cells) = rect.cells() {
            for key in cells {
                if let Some(row) = self.cells.get(&key) {
                    hits.extend(row.iter().filter(visible).copied());
                }
            }
            hits.extend(self.large.iter().filter(visible).copied());
        } else {
            hits.extend(self.boxes.keys().filter(visible).copied());
        }
        hits.sort_unstable();
        hits.dedup();
        hits
    }
}

#[derive(Default)]
struct Edge {
    ends: [Id; 2],
    bends: Option<Rect>,
    ports: [[f32; 4]; 2],
    labels: Vec<Rect>,
    stroke: Vec<[f32; 4]>,
}

/// 点到线段的精确距离。输入为 GPU 最终细分出的起点与向量，虚线空隙保留连续点击区。
fn touches([x, y]: Point, [a, b, u, v]: [f32; 4], r: f32) -> bool {
    let t = (((x - a) * u + (y - b) * v) / (u * u + v * v)).clamp(0., 1.);
    (x - a - t * u).powi(2) + (y - b - t * v).powi(2) <= r * r
}

/// 交互状态与 WebGPU 表面同生命周期，清空纹理不改变选区和正在进行的手势。
#[derive(Default)]
pub(crate) struct Topology {
    nodes: Index,
    edges: Index,
    links: HashMap<Id, Edge>,
    adjacent: HashMap<Id, Vec<Id>>,
    selected: HashSet<Id>,
    drag: Option<(Id, Point, Point)>,
    dirty: HashSet<Id>,
    moved: HashSet<Id>,
    /// 一次手势只保留每台设备最初的矩形，途经位置不会污染避障脏区。
    origins: HashMap<Id, Rect>,
    parts: HashMap<Id, Vec<(u32, Rect)>>,
}

impl Topology {
    /// 单次更新收集前后位置涉及的路径，分批写入完成后再统一重排相邻端口。
    pub fn nodes(&mut self, rows: &[f32]) {
        for row in rows.chunks_exact(5) {
            let id = row[0] as Id;
            let rect = Rect(row[1..].try_into().unwrap());
            if self.nodes.boxes.get(&id) == Some(&rect) {
                continue;
            }
            if let Some(old) = self.nodes.boxes.get(&id) {
                self.dirty.extend(self.edges.query(old.expand(12.), 0.));
            }
            if !self.links.is_empty() {
                self.dirty.extend(self.edges.query(rect.expand(12.), 0.));
            }
            self.nodes.set(id, rect);
            self.moved.insert(id);
            for key in self.adjacent.get(&id).into_iter().flatten() {
                self.moved.extend(self.links[key].ends);
            }
        }
    }
    /// 预览只移动已连接端口，不做端口换面，也不让沿途交叉线失效。
    /// 新增设备仍需正常布局，防止协作快照缺少锚点。松手后统一处理尺寸变化。
    pub fn preview_nodes(&mut self, rows: &[f32]) {
        for row in rows.chunks_exact(5) {
            let id = row[0] as Id;
            let next = Rect(row[1..].try_into().unwrap());
            let Some(&old) = self.nodes.boxes.get(&id) else {
                self.nodes(row);
                continue;
            };
            if old == next {
                continue;
            }
            self.origins.entry(id).or_insert(old);
            self.nodes.set(id, next);
            for &key in self.adjacent.get(&id).into_iter().flatten() {
                let edge = self.links.get_mut(&key).unwrap();
                let end = usize::from(edge.ends[1] == id);
                let port = &mut edge.ports[end];
                port[0] += next.0[0] - old.0[0];
                port[1] += next.0[1] - old.0[1];
                self.dirty.insert(key);
            }
        }
    }

    /// 在最后一次预览写入后、flush 前调用。一次性恢复正常布局并检查起点和落点。
    /// 取消拖动时宿主先写回原位，此时只恢复关联端口，不打扰经过的其他线。
    pub fn finish_moves(&mut self) {
        for (id, old) in std::mem::take(&mut self.origins) {
            let Some(&rect) = self.nodes.boxes.get(&id) else {
                continue;
            };
            if old != rect {
                self.dirty.extend(self.edges.query(old.expand(12.), 0.));
                self.dirty.extend(self.edges.query(rect.expand(12.), 0.));
            }
            self.moved.insert(id);
            for &key in self.adjacent.get(&id).into_iter().flatten() {
                self.moved.extend(self.links[&key].ends);
                // 端口保持同侧时坐标已经是最终值，预览线仍需切换到正式路径。
                self.dirty.insert(key);
            }
        }
    }

    /// 先解绑旧邻接。对端被移除时同样要重排剩下的接口。
    fn unlink(&mut self, id: Id) {
        if let Some(old) = self.links.remove(&id) {
            for end in old.ends {
                if let Some(keys) = self.adjacent.get_mut(&end) {
                    keys.retain(|&k| k != id);
                }
                self.moved.insert(end);
            }
        }
        self.edges.remove(id);
        self.dirty.remove(&id);
    }
    pub fn remove(&mut self, nodes: &[Id], edges: &[Id]) {
        for &id in edges {
            self.unlink(id);
        }
        for &id in nodes {
            for key in self.adjacent.remove(&id).unwrap_or_default() {
                self.unlink(key);
            }
            if let Some(rect) = self.nodes.boxes.get(&id) {
                self.dirty.extend(self.edges.query(rect.expand(12.), 0.));
            }
            if let Some(origin) = self.origins.remove(&id) {
                self.dirty.extend(self.edges.query(origin.expand(12.), 0.));
            }
            self.nodes.remove(id);
            self.parts.remove(&id);
            self.selected.remove(&id);
            if self.drag.is_some_and(|d| d.0 == id) {
                self.drag = None;
            }
        }
    }
    /// 折点包围盒参与首次裁剪。即使两个端点都在屏外，跨屏连接也会进入绘制队列。
    pub fn edges(&mut self, rows: &[f32]) -> bool {
        if rows.chunks_exact(7).any(|r| {
            r[1] == r[2]
                || !self.nodes.boxes.contains_key(&(r[1] as Id))
                || !self.nodes.boxes.contains_key(&(r[2] as Id))
        }) {
            return false;
        }
        for row in rows.chunks_exact(7) {
            let id = row[0] as Id;
            let ends = [row[1] as Id, row[2] as Id];
            let bends = (row[3] <= row[5]).then(|| Rect(row[3..].try_into().unwrap()));
            self.unlink(id);
            self.links.insert(
                id,
                Edge {
                    ends,
                    bends,
                    ..Default::default()
                },
            );
            for end in ends {
                self.adjacent.entry(end).or_default().push(id);
                self.moved.insert(end);
            }
        }
        true
    }
    /// 选择距离最短的两边中点，距离相同保持左上右下枚举顺序。
    fn sides(&self, [a, b]: [Id; 2]) -> [usize; 2] {
        let midpoints = |id| {
            let rect = self.nodes.boxes[&id];
            let [x, y, r, s] = rect.0;
            let [cx, cy] = rect.center();
            [[x, cy], [cx, y], [r, cy], [cx, s]]
        };
        let mut best = f32::INFINITY;
        let mut pair = [0, 0];
        for (i, [ax, ay]) in midpoints(a).iter().enumerate() {
            for (j, [bx, by]) in midpoints(b).iter().enumerate() {
                let d = (ax - bx).powi(2) + (ay - by).powi(2);
                if d < best {
                    pair = [i, j];
                    best = d;
                }
            }
        }
        pair
    }
    /// 同面按对端极角分配端口。平行线使用稳定编号破同角，保持两端不交叉。
    pub fn flush(&mut self) -> Vec<Id> {
        for id in std::mem::take(&mut self.moved) {
            let Some(&rect) = self.nodes.boxes.get(&id) else {
                continue;
            };
            let [cx, cy] = rect.center();
            let mut sides: [Vec<_>; 4] = Default::default();
            for &key in self.adjacent.get(&id).into_iter().flatten() {
                let ends = self.links[&key].ends;
                let out = usize::from(ends[1] == id);
                let side = self.sides(ends)[out];
                let [dx, dy] = SIDES[side];
                let [x, y] = self.nodes.boxes[&ends[1 - out]].center();
                let (x, y) = (x - cx, y - cy);
                let angle = if dx != 0. { y } else { x }.atan2(x * dx + y * dy);
                let order = (dy - dx) * if out == 0 { key as f32 } else { -(key as f32) };
                sides[side].push((angle, order, key, out));
            }
            let [x, y, r, s] = rect.0;
            for (side, entries) in sides.iter_mut().enumerate() {
                let [dx, dy] = SIDES[side];
                entries
                    .sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                for (i, &(_, _, key, out)) in entries.iter().enumerate() {
                    let t = (i + 1) as f32 / (entries.len() + 1) as f32;
                    let px = if dx == 0. { t } else { (dx + 1.) / 2. };
                    let py = if dy == 0. { t } else { (dy + 1.) / 2. };
                    let edge = self.links.get_mut(&key).unwrap();
                    let port = [x + (r - x) * px, y + (s - y) * py, dx, dy];
                    // 对端参与排序不代表它的每条线都改变了位置。
                    if edge.ports[out] != port {
                        edge.ports[out] = port;
                        self.dirty.insert(key);
                    }
                }
            }
        }
        let changed = std::mem::take(&mut self.dirty);
        for id in &changed {
            let edge = &self.links[id];
            self.edges.set(*id, self.bounds(edge));
        }
        changed.into_iter().collect()
    }
    fn bounds(&self, edge: &Edge) -> Rect {
        let [a, b] = edge.ends;
        let rect = self.nodes.boxes[&a].extend(self.nodes.boxes[&b]);
        edge.bends.map_or(rect, |other| rect.extend(other))
    }
    pub fn ports(&self, id: Id) -> Vec<f32> {
        self.links
            .get(&id)
            .map(|e| e.ports.concat())
            .unwrap_or_default()
    }
    /// 复用本帧细分曲线，标签沿用实际纹理宽度。只对有可见实例的边保留精确命中数据。
    pub fn route(&mut self, id: Id, data: &[f32], stride: usize, labels: &[f32]) {
        let Some(edge) = self.links.get_mut(&id) else {
            return;
        };
        edge.stroke = data
            .chunks_exact(stride)
            .map(|row| row[..4].try_into().unwrap())
            .collect();
        edge.labels = labels
            .chunks_exact(4)
            .map(|r| Rect(r.try_into().unwrap()))
            .collect();
        let edge = &self.links[&id];
        let mut bounds = self.bounds(edge);
        for &[x, y, dx, dy] in &edge.stroke {
            bounds = bounds.extend(Rect([
                x.min(x + dx),
                y.min(y + dy),
                x.max(x + dx),
                y.max(y + dy),
            ]));
        }
        for &r in &edge.labels {
            bounds = bounds.extend(r);
        }
        self.edges.set(id, bounds);
    }
    pub fn query(&self, edges: bool, rect: Rect, ratio: f32) -> Vec<Id> {
        if edges {
            self.edges.query(rect, ratio)
        } else {
            self.nodes.query(rect, ratio)
        }
    }
    /// 子区域坐标相对设备原点；接线按钮可超出设备矩形，按最后声明的区域优先命中。
    pub fn parts(&mut self, id: Id, rows: &[f32]) {
        if rows.is_empty() {
            self.parts.remove(&id);
            return;
        }
        self.parts.insert(
            id,
            rows.chunks_exact(5)
                .map(|r| (r[0] as u32, Rect(r[1..].try_into().unwrap())))
                .collect(),
        );
    }
    pub fn hit(&self, x: f32, y: f32, r: f32) -> Vec<Id> {
        let point = Rect([x, y, x, y]);
        for id in self.nodes.query(point.expand(32.), 0.).into_iter().rev() {
            let rect = self.nodes.boxes[&id];
            let [a, b, _, _] = rect.0;
            let local = Rect([x - a, y - b, x - a, y - b]);
            for &(part, area) in self.parts.get(&id).into_iter().flatten().rev() {
                if area.overlaps(local, 0.) {
                    return vec![1, id, part];
                }
            }
            if rect.overlaps(point, 0.) {
                return vec![1, id, 0];
            }
        }
        let mut line = None;
        for id in self.edges.query(point.expand(r), 0.).into_iter().rev() {
            let edge = &self.links[&id];
            if let Some(i) = edge.labels.iter().position(|b| b.overlaps(point, 0.)) {
                return vec![2, id, i as u32 + 1];
            }
            if line.is_none() && edge.stroke.iter().any(|&s| touches([x, y], s, r)) {
                line = Some(id);
            }
        }
        line.map_or_else(Vec::new, |id| vec![2, id, 0])
    }
    /// 框选和区域移动只读选中设备的邻接表。只在源端收集，双向和并行连线各返回一次。
    pub fn internal_edges(&self, ids: &[Id]) -> Vec<Id> {
        let group: HashSet<_> = ids.iter().copied().collect();
        let mut result = Vec::new();
        for &id in &group {
            for &key in self.adjacent.get(&id).into_iter().flatten() {
                let [source, target] = self.links[&key].ends;
                if source == id && group.contains(&target) {
                    result.push(key);
                }
            }
        }
        result
    }
    pub fn selection(&mut self, ids: &[Id]) -> Vec<Id> {
        let next = ids
            .iter()
            .filter(|k| self.nodes.boxes.contains_key(k))
            .copied()
            .collect();
        let changed = self.selected.symmetric_difference(&next).copied().collect();
        self.selected = next;
        changed
    }
    /// 起点和按下位置始终使用世界坐标。外层附加吸附、权限和区域限制后经 nodes 写回。
    pub fn begin_drag(&mut self, id: Id, x: f32, y: f32) -> bool {
        self.drag = self
            .nodes
            .boxes
            .get(&id)
            .map(|r| (id, [x, y], [r.0[0], r.0[1]]));
        self.drag.is_some()
    }
    pub fn drag_to(&mut self, x: f32, y: f32, end: bool) -> Vec<f32> {
        let Some((_, [a, b], [ox, oy])) = self.drag else {
            return Vec::new();
        };
        if end {
            self.drag = None;
        }
        vec![ox + x - a, oy + y - b]
    }
    /// 保持屏幕锚点下的世界坐标固定，再应用同一坐标系的平移量。
    pub fn camera([x, y, z, px, py, next, dx, dy]: [f64; 8]) -> Vec<f64> {
        vec![
            px - (px - x) * next / z + dx,
            py - (py - y) * next / z + dy,
            next,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_pick_drag_and_remove() {
        let mut g = Topology::default();
        g.nodes(&[1., 0., 0., 100., 100., 2., 200., 0., 300., 100.]);
        assert!(g.edges(&[1., 1., 2., 1., 1., 0., 0.]));
        assert_eq!(g.flush(), vec![1]);
        assert_eq!(g.ports(1), [100., 50., 1., 0., 200., 50., -1., 0.]);
        g.route(1, &[100., 50., 100., 0.], 4, &[120., 40., 130., 60.]);
        assert_eq!(g.hit(125., 45., 1.), [2, 1, 1]);
        assert_eq!(g.hit(149., 54., 5.), [2, 1, 0]);
        assert!(g.hit(150., 60., 5.).is_empty());
        assert_eq!(g.query(false, Rect([80., 0., 250., 100.]), 0.3), [2]);
        assert_eq!(g.internal_edges(&[1, 1, 2, 99]), [1]);
        assert!(g.internal_edges(&[2, 99]).is_empty());
        assert_eq!(g.selection(&[1, 99]), [1]);
        assert!(g.begin_drag(1, 5., 6.));
        assert_eq!(g.drag_to(-5., 20., true), [-10., 14.]);
        g.remove(&[1], &[]);
        assert!(g.hit(149., 54., 5.).is_empty());
        assert_eq!(
            Topology::camera([10., 20., 1., 20., 30., 2., 2., 3.]),
            [2., 13., 2.]
        );
    }

    /// 同角度的连接按端口编号稳定排序。换面后仍要保持两端对应，远处连接不参与更新。
    #[test]
    fn parallel_ports_and_partial_updates() {
        let mut scene = Topology::default();
        scene.nodes(&[
            1., -90., 0., 0., 60., 2., 240., 0., 330., 60., 3., 500., 600., 590., 660., 4., 800.,
            600., 890., 660.,
        ]);
        assert!(scene.edges(&[
            1., 1., 2., 1., 1., 0., 0., 2., 1., 2., 1., 1., 0., 0., 3., 3., 4., 1., 1., 0., 0.
        ]));
        scene.flush();
        assert_eq!(scene.ports(1), [0., 40., 1., 0., 240., 40., -1., 0.]);
        assert_eq!(scene.ports(2), [0., 20., 1., 0., 240., 20., -1., 0.]);
        scene.nodes(&[2., -90., 300., 0., 360.]);
        let mut changed = scene.flush();
        changed.sort_unstable();
        assert_eq!(changed, [1, 2]);
        assert_eq!(scene.ports(1), [-60., 60., 0., 1., -60., 300., 0., -1.]);
        assert_eq!(scene.ports(2), [-30., 60., 0., 1., -30., 300., 0., -1.]);
        scene.remove(&[], &[2]);
        assert_eq!(scene.flush(), [1]);
        assert_eq!(scene.ports(1)[0], -45.);
    }

    /// 两端都在屏外的长线仍须被视口发现。删除拖动源后不得继续投影指针。
    #[test]
    fn crossing_edge_and_cancelled_drag() {
        let mut scene = Topology::default();
        scene.nodes(&[1., -10090., 0., -10000., 60., 2., 10000., 0., 10090., 60.]);
        assert!(scene.edges(&[1., 1., 2., 0., 100., 0., 100.]));
        scene.flush();
        let window = Rect([-5., 90., 5., 105.]);
        assert!(scene.query(false, window, 0.).is_empty());
        assert_eq!(scene.query(true, window, 0.), [1]);
        scene.parts(1, &[4., 90., 0., 110., 20.]);
        assert_eq!(scene.hit(-9990., 10., 1.), [1, 1, 4]);
        assert!(scene.begin_drag(1, -10000., 10.));
        scene.remove(&[1], &[]);
        assert!(scene.drag_to(0., 0., false).is_empty());
        assert!(scene.query(true, window, 0.).is_empty());
    }

    /// 从一条无关线移向第三条线，跨过中间线。只有起点和终点需要重新判断避障。
    #[test]
    fn motion_excludes_passed_edges_and_restores_cancelled_ports() {
        let mut g = Topology::default();
        g.nodes(&[1., 50., 0., 60., 10., 2., 600., 0., 610., 10.]);
        for i in 0..3 {
            let y = i as f32 * 200.;
            let id = 3. + i as f32 * 2.;
            g.nodes(&[id, 0., y, 10., y + 10., id + 1., 100., y, 110., y + 10.]);
            assert!(g.edges(&[i as f32 + 2., id, id + 1., 1., 1., 0., 0.]));
        }
        assert!(g.edges(&[1., 1., 2., 1., 1., 0., 0.]));
        g.flush();
        let original = g.ports(1);
        g.preview_nodes(&[1., 50., 200., 60., 210.]);
        assert_eq!(g.flush(), [1]);
        assert_eq!(g.ports(1)[1], original[1] + 200.);
        g.preview_nodes(&[1., 50., 0., 60., 10.]);
        g.finish_moves();
        assert_eq!(g.flush(), [1]);
        assert_eq!(g.ports(1), original);
        g.preview_nodes(&[1., 50., 200., 60., 210.]);
        g.flush();
        g.preview_nodes(&[1., 50., 400., 60., 410.]);
        g.finish_moves();
        let mut changed = g.flush();
        changed.sort_unstable();
        assert_eq!(changed, [1, 2, 4]);
    }
}
