use flow_core::Point;
use flow_ui_render::Viewport;

const DURATION_MS: f64 = 84.0;
const COARSE_STEP: f32 = 0.08;
const MAX_FRAME_RATIO: f32 = 1.2;

pub(crate) struct WheelZoom {
    from: Viewport,
    pub anchor: Point,
    target: f32,
    start_ms: f64,
    last_frame_ms: f64,
}

impl WheelZoom {
    pub fn target(pending: Option<&Self>, viewport: Viewport, step: f32) -> (f32, f32) {
        let previous = pending.map_or(viewport.zoom, |motion| motion.target);
        let mut next = (previous * step.exp()).clamp(Viewport::MIN_ZOOM, Viewport::MAX_ZOOM);
        // 多次相乘可能停在边界内几个浮点单位，避免下一次滚动只为这点误差启动动画。
        if step > 0.0 && next >= Viewport::MAX_ZOOM * (1.0 - 8.0 * f32::EPSILON) {
            next = Viewport::MAX_ZOOM;
        } else if step < 0.0 && next <= Viewport::MIN_ZOOM * (1.0 + 8.0 * f32::EPSILON) {
            next = Viewport::MIN_ZOOM;
        }
        (previous, next)
    }

    pub fn should_animate(pending: Option<&Self>, step: f32) -> bool {
        pending.is_some() || step.abs() >= COARSE_STEP
    }

    pub fn retarget(
        pending: Option<&Self>,
        from: Viewport,
        anchor: Point,
        target: f32,
        now: f64,
    ) -> Option<Self> {
        // 同一帧的滚轮增量累加到目标比例，从已显示的位置继续，避免连续输入反复重置首帧。
        let start_ms = pending.map_or(now, |motion| motion.last_frame_ms);
        (target != from.zoom).then_some(Self {
            from,
            anchor,
            target,
            start_ms,
            last_frame_ms: start_ms,
        })
    }

    pub fn advance(&mut self, viewport: &mut Viewport, now: f64) -> bool {
        self.last_frame_ms = now;
        let t = ((now - self.start_ms) / DURATION_MS).clamp(0.0, 1.0) as f32;
        let zoom = if t >= 1.0 {
            self.target
        } else {
            // 在对数空间插值，使放大和缩小的相对速度一致。
            self.from.zoom * ((self.target / self.from.zoom).ln() * t * (2.0 - t)).exp()
        };
        // 浏览器停顿期间可能积累多次输入。分帧追赶，仍然从同一个世界坐标锚点投影。
        let zoom = zoom.clamp(
            viewport.zoom / MAX_FRAME_RATIO,
            viewport.zoom * MAX_FRAME_RATIO,
        );
        *viewport = self.from;
        viewport.set_zoom_at(self.anchor, zoom);
        viewport.zoom == self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_near_limits_settles_exactly_and_allows_immediate_reversal() {
        for (almost, limit, step) in [(2.9999988_f32, 3.0, 0.3_f32), (0.05000002, 0.05, -0.3)] {
            let mut view = Viewport::new(0.0, 0.0, almost / step.exp());
            let (_, next) = WheelZoom::target(None, view, step);
            assert_eq!(next, limit);
            view.zoom = next;
            assert_eq!(WheelZoom::target(None, view, step), (limit, limit));
            assert_ne!(WheelZoom::target(None, view, -step).1, limit);
        }
    }

    #[test]
    fn coarse_wheel_keeps_anchor_and_finishes_exactly() {
        let mut view = Viewport::new(-23.0, 36.0, 0.55);
        let anchor = Point::new(660.0, 321.0);
        let world = view.screen_to_world(anchor);
        let (_, target) = WheelZoom::target(None, view, 0.3);
        let mut motion = WheelZoom::retarget(None, view, anchor, target, 0.0).unwrap();
        for time in [8.0, 16.0, 41.0, 75.0] {
            let previous = view.zoom;
            assert!(!motion.advance(&mut view, time));
            assert!(previous < view.zoom && view.zoom < target);
            let screen = view.world_to_screen(world);
            assert!((anchor.x - screen.x).abs() < 0.001 && (anchor.y - screen.y).abs() < 0.001);
        }
        assert!(motion.advance(&mut view, DURATION_MS));
        assert_eq!(view.zoom, target);
    }

    #[test]
    fn a_late_frame_catches_up_without_jumping_or_losing_the_target() {
        let mut view = Viewport::default();
        for target in [3.0, 0.05, 3.0] {
            let mut motion = WheelZoom::retarget(None, view, Point::ZERO, target, 0.0).unwrap();
            for frame in 0..24 {
                let before = view.zoom;
                let done = motion.advance(&mut view, 100.0 + 6.0 * frame as f64);
                let ratio = (before / view.zoom).max(view.zoom / before);
                assert!(ratio <= MAX_FRAME_RATIO + 1e-6);
                if done {
                    break;
                }
            }
            assert_eq!(view.zoom, target);
        }
    }

    #[test]
    fn wheel_burst_accumulates_without_queuing_extra_motion_at_the_limit() {
        let mut view = Viewport::new(0.0, 0.0, 2.0);
        let anchor = Point::ZERO;
        assert!(!WheelZoom::should_animate(None, 0.03));
        assert!(WheelZoom::should_animate(None, -0.3));
        let mut pending = None;
        for i in 0..2 {
            let (_, target) = WheelZoom::target(pending.as_ref(), view, 0.3);
            pending = WheelZoom::retarget(pending.as_ref(), view, anchor, target, i as f64);
        }
        assert_eq!(WheelZoom::target(pending.as_ref(), view, 0.3), (3.0, 3.0));
        let motion = pending.as_mut().unwrap();
        assert!(!motion.advance(&mut view, 12.0));
        assert!(view.zoom > 2.0 && view.zoom < 3.0);
        let (_, reverse) = WheelZoom::target(Some(motion), view, -0.3);
        assert!(reverse < 3.0);
        assert!(WheelZoom::retarget(Some(motion), view, anchor, view.zoom, 15.0).is_none());
        assert!(!motion.advance(&mut view, 95.0));
        assert!(motion.advance(&mut view, 101.0));
        assert_eq!(view.zoom, 3.0);
    }
}
