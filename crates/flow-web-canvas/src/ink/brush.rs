//! 写实、马克笔和手绘共用弧长采样。随机序列、压力阈值和复描与既有白板笔刷保持一致。
//! 只有显示几何会平滑，擦除后的分段仍沿用整笔种子和绝对弧长。
use super::Point;

pub(super) struct Brush {
    mode: u8,
    pub(super) length: f64,
    flat: bool,
    noise: Vec<[f64; 256]>,
}

impl Brush {
    /// 老笔迹没有保存种子时按原始点集生成，不能根据擦除后的点集重新取种。
    pub fn new(mode: u8, seed: f64, xy: &[f64], length: f64, flat: bool) -> Self {
        let mut noise = Vec::new();
        if mode == 2 {
            let mut state = if seed >= 0. {
                seed as u32
            } else {
                xy.iter().fold(0x811c9dc5_u32, |hash, v| {
                    (hash ^ ((v * 10. + 0.5).floor() as i64 as u32)).wrapping_mul(0x01000193)
                })
            };
            for _ in 0..4 {
                noise.push(std::array::from_fn(|_| {
                    state = state.wrapping_add(0x6d2b79f5);
                    let mut t = (state ^ (state >> 15)).wrapping_mul(state | 1);
                    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
                    (t ^ (t >> 14)) as f64 / 2147483648. - 1.
                }));
            }
        }
        Self {
            mode,
            length,
            flat,
            noise,
        }
    }

    /// 相邻噪声值平滑过渡，避免在采样网格边界出现尖刺。
    fn sample(&self, n: usize, t: f64) -> f64 {
        let table = &self.noise[n];
        let i = t.floor() as usize & 255;
        let k = t - t.floor();
        table[i] + (table[(i + 1) & 255] - table[i]) * k * k * (3. - 2. * k)
    }

    /// 沿局部法向叠加手腕和笔尖的微小偏移，首尾逐渐收敛。
    fn displace(&self, points: &[Point], n: usize, amp: f64) -> Vec<Point> {
        points
            .iter()
            .copied()
            .enumerate()
            .map(|(i, p)| {
                let a = points[i.saturating_sub(1)];
                let b = points[(i + 1).min(points.len() - 1)];
                let size = a.distance(b);
                if size == 0. {
                    return p;
                }
                let edge = (p.s.min(self.length - p.s) / 12.).clamp(0., 1.);
                let d = (amp * self.sample(n, p.s / 40.) + 0.3 * self.sample(n, p.s / 6.5 + 64.))
                    * (0.3 + 0.7 * edge)
                    / size;
                Point {
                    x: p.x - (b.y - a.y) * d,
                    y: p.y + (b.x - a.x) * d,
                    ..p
                }
            })
            .collect()
    }

    /// 主笔两端少量延伸，缺口处不外伸。虚线只画主笔，保持原来的线型节奏。
    pub fn draw(&self, run: &[Point], mut emit: impl FnMut(&[Point], f64, f64)) {
        if self.mode == 0 || run[0].distance(*run.last().unwrap()) == 0. && run.len() == 2 {
            return emit(run, 1., 1.);
        }
        let base = smooth(run, if self.mode == 1 { 3 } else { 2 }, self.length);
        if self.mode == 1 {
            return emit(&curve(&base), 1., 1.);
        }
        let first = base[0].s;
        let last = base.last().unwrap().s;
        let mut main = self.displace(&base, 0, 1.2);
        let extend = |p: Point, q: Point, s: f64| {
            let k = (0.8 + 0.7 * (self.sample(2, s / 13. + 7.) + 1.)) / p.distance(q).max(1e-9);
            Point {
                x: p.x + (p.x - q.x) * k,
                y: p.y + (p.y - q.y) * k,
                s,
            }
        };
        let n = main.len();
        if last >= self.length - 1e-6 {
            main.push(extend(main[n - 1], main[n - 2], self.length));
        }
        if first <= 1e-6 {
            main.insert(0, extend(main[0], main[1], 0.));
        }
        if self.flat {
            return emit(&curve(&main), 1., 1.);
        }
        emit(&curve(&main), 0.5, 1.);
        let pressure = main
            .iter()
            .map(|p| {
                let k = (p.s.min(self.length - p.s) / 20.).clamp(0., 1.);
                (0.38 + 0.62 * k * k * (3. - 2. * k))
                    * (1. + 0.24 * self.sample(3, p.s / 55.) + 0.1 * self.sample(3, p.s / 15. + 7.))
            })
            .collect::<Vec<_>>();
        for (threshold, weight) in [(0.7, 0.66), (0.9, 0.83), (1.1, 1.)] {
            let mut start = 0;
            for i in 0..=main.len() {
                if i < main.len() && pressure[i] >= threshold {
                    continue;
                }
                if i > start + 1 {
                    emit(&curve(&main[start..i]), weight, 1.);
                }
                start = i + 1;
            }
        }
        let from = first + 2. + 3. * (self.sample(2, first / 19. + 3.) + 1.);
        let to = last - 2. - 3. * (self.sample(2, last / 23. + 9.) + 1.);
        let echo = base
            .into_iter()
            .filter(|p| p.s >= from && p.s <= to)
            .collect::<Vec<_>>();
        if echo.len() > 1 {
            emit(&curve(&self.displace(&echo, 1, 1.4)), 0.4, 0.32);
        }
    }
}

/// 按绝对弧长等距取样。异常超长输入提高采样间距，保证单笔不会无限分配内存。
fn smooth(run: &[Point], radius: usize, length: f64) -> Vec<Point> {
    let step = 2_f64.max(length / 65536.);
    let mut samples = vec![run[0]];
    let mut next = ((run[0].s + 1e-6) / step).ceil() * step;
    for p in run.windows(2) {
        while next < p[1].s {
            samples.push(p[0].lerp(p[1], (next - p[0].s) / (p[1].s - p[0].s)));
            next += step;
        }
    }
    let last = *run.last().unwrap();
    if samples.len() == 1 || last.s - samples.last().unwrap().s > 1e-6 {
        samples.push(last);
    }
    samples
        .iter()
        .copied()
        .enumerate()
        .map(|(i, p)| {
            if i == 0 || i + 1 == samples.len() {
                return p;
            }
            let window = &samples[i.saturating_sub(radius)..(i + radius + 1).min(samples.len())];
            let n = window.len() as f64;
            Point {
                x: window.iter().map(|p| p.x).sum::<f64>() / n,
                y: window.iter().map(|p| p.y).sum::<f64>() / n,
                ..p
            }
        })
        .collect()
}

/// 复用笔刷原来的十分之一单位精度，按二次曲线的弯曲程度分段，直线段无需额外顶点。
fn curve(points: &[Point]) -> Vec<Point> {
    let round = |p: Point| Point {
        x: (p.x * 10. + 0.5).floor() / 10.,
        y: (p.y * 10. + 0.5).floor() / 10.,
        ..p
    };
    let mut out = vec![round(points[0])];
    for pair in points[1..].windows(2) {
        let a = *out.last().unwrap();
        let b = round(pair[0]);
        let c = round(pair[0].lerp(pair[1], 0.5));
        let steps = (b.distance(a.lerp(c, 0.5)) * 8.)
            .sqrt()
            .ceil()
            .clamp(1., 12.) as usize;
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            out.push(a.lerp(b, t).lerp(b.lerp(c, t), t));
        }
    }
    out.push(round(*points.last().unwrap()));
    out
}
