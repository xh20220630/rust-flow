//! 实时笔迹只追加新采样。稳定前缀的图元保留在原位，收笔后由正常记录接管索引、擦除和历史。
use super::{Pen, Point, brush::Brush};

/// 平滑窗口、收笔压力和复描的影响范围均小于 48 个弧长单位。保留前后各一个窗口，
/// 让裁切处的控制点有完整的相邻采样，并沿用从首点开始的绝对弧长和随机种子。
const WINDOW: f64 = 48.;

pub(crate) struct Preview {
    pen: Pen,
    brush: Option<Brush>,
    tail: Vec<Point>,
    stable_until: f64,
    stable_len: usize,
    arc: f64,
    changing: Vec<f32>,
}

impl Preview {
    /// 样式每笔只传一次，手绘噪声表和已完成的虚线相位不会随采样批次重置。
    pub fn new(style: &[f64]) -> Result<Self, &'static str> {
        let &[r, g, b, alpha, width, dash, gap, mode, seed] = style else {
            return Err("预览笔刷参数不完整");
        };
        if !style.iter().all(|v| v.is_finite())
            || width <= 0.
            || dash < 0.
            || gap < 0.
            || ![0., 1., 2.].contains(&mode)
        {
            return Err("无效的预览笔刷");
        }
        Ok(Self {
            pen: Pen {
                color: [r, g, b, alpha],
                width,
                dash,
                gap,
            },
            brush: (mode != 0.).then(|| Brush::new(mode as u8, seed, &[], 0., dash + gap > 0.)),
            tail: Vec::new(),
            stable_until: -1.,
            stable_len: 0,
            arc: 0.,
            changing: Vec::new(),
        })
    }

    /// data 是当前预览表面复用的实例缓冲，不会进入静态场景的 items、空间索引或图集。
    pub fn append(&mut self, xy: &[f64], data: &mut Vec<f32>) -> Result<(), &'static str> {
        let (pairs, remainder) = xy.as_chunks::<2>();
        if !remainder.is_empty()
            || pairs.is_empty()
            || !xy.iter().all(|p| p.is_finite() && p.abs() <= 1e12)
        {
            return Err("预览坐标无效");
        }
        data.truncate(self.stable_len);
        for &[x, y] in pairs {
            let mut p = Point { x, y, s: 0. };
            if let Some(&a) = self.tail.last() {
                let ds = a.distance(p);
                if ds == 0. {
                    continue;
                }
                p.s = a.s + ds;
                if self.brush.is_none() {
                    data.extend_from_slice(&self.pen.segment(a, p, a.s));
                    self.tail.clear();
                    self.stable_len = data.len();
                }
            }
            self.tail.push(p);
        }
        let last = *self.tail.last().unwrap();
        if last.s == 0. {
            // 点按也要显示圆点。开始移动后该占位段会被第一条真实线段覆盖。
            data.extend_from_slice(&self.pen.segment(last, last, 0.));
            return Ok(());
        }
        let Some(brush) = &mut self.brush else {
            return Ok(());
        };
        brush.length = last.s;
        let until = last.s - WINDOW;
        let mut frozen_arc = self.arc;
        self.changing.clear();
        brush.draw(&self.tail, |run, weight, opacity| {
            let mut pen = self.pen;
            pen.width *= weight;
            pen.color[3] *= opacity;
            let mut arc = self.arc;
            for pair in run.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if b.s <= self.stable_until {
                    continue;
                }
                let segment = pen.segment(a, b, arc);
                arc += a.distance(b);
                if b.s <= until {
                    data.extend_from_slice(&segment);
                    frozen_arc = arc;
                } else {
                    self.changing.extend_from_slice(&segment);
                }
            }
        });
        self.arc = frozen_arc;
        self.stable_len = data.len();
        self.stable_until = until;
        data.extend_from_slice(&self.changing);
        let keep = self
            .tail
            .partition_point(|p| p.s < until - WINDOW)
            .saturating_sub(1);
        self.tail.drain(..keep);
        Ok(())
    }
}
