//! 在原生和浏览器目标上共用同一组几何断言，无需创建 GPU 设备。
use super::*;

/// 横线居中，外框留有上下空白，便于区分矩形覆盖与真实命中。
fn line(layer: i32, rotation: f64, cuts: &[u32], mode: f64) -> (Stroke, Vec<f32>) {
    Stroke::build(
        layer,
        &[0., 10., 50., 10., 100., 10.],
        cuts,
        &[
            0., 0., 100., 20., 100., 20., rotation, 1., 0., 0., 1., 2., 0., 0., mode, 42., 1.,
        ],
    )
    .unwrap()
}

#[test]
fn hit_order_marquee_and_drag_share_the_index() {
    let mut ink = Ink::default();
    ink.set(1, line(3, 0., &[], 0.).0);
    ink.set(2, line(6, 90., &[], 0.).0);
    assert_eq!(ink.hit(50., 10., 6.), 2);
    assert_eq!(ink.hit(0., 16.1, 6.), 0);
    assert!(ink.query(Rect([0., 0., 100., 7.]), 20.).is_empty());
    assert_eq!(ink.query(Rect([0., 0., 19.6, 20.]), 20.), vec![1]);
    ink.moving.insert(2);
    ink.offset = [300., 0.];
    assert_eq!(ink.hit(50., 10., 6.), 1);
    assert_eq!(ink.hit(350., 10., 6.), 2);
    assert_eq!(ink.query(Rect([325., -50., 390., 70.]), 20.), vec![2]);
    ink.remove(2);
    assert_eq!(ink.hit(350., 10., 6.), 0);
}

#[test]
fn object_eraser_samples_once_per_frame_and_keeps_topmost_hits() {
    let mut ink = Ink::default();
    ink.set(1, line(1, 0., &[], 0.).0);
    ink.set(2, line(2, 90., &[], 0.).0);
    assert_eq!(ink.objects(&[50., 10.], 1.), [50., 10., 2.]);
    let sweep = ink.objects(&[20., 10., 80., 10.], 2.);
    assert_eq!(sweep.len(), 20 * 3);
    assert_eq!(&sweep[27..30], [50., 10., 2.]);
    assert_eq!(&sweep[57..], [80., 10., 1.]);
    assert_eq!(ink.objects(&[0., 90.], 1.), [0., 90., 0.]);
}

#[test]
fn rotated_sweeps_merge_and_gaps_are_not_selectable() {
    let mut ink = Ink::default();
    ink.set(4, line(1, 90., &[], 0.).0);
    assert_eq!(
        ink.erase(&[0., 10., 100., 10., 0., 10.], 18., 1.),
        [4, 400000, 600000]
    );
    assert_eq!(
        ink.erase(&[50., 10., 50., 10.], 18., 2.),
        [4, 450000, 550000]
    );
    ink.set(4, line(1, 90., &[400000, 600000], 0.).0);
    assert_eq!(ink.hit(50., 10., 12.), 0);
    assert!(ink.query(Rect([30., 2., 80., 18.]), 10.).is_empty());
    assert!(ink.erase(&[0., 10., 100., 10.], 8., 1.).is_empty());
    assert_eq!(
        ink.erase(&[50., -50., 50., 80.], 8., 1.),
        [4, 0, 400000, 4, 600000, 1000000]
    );
}

#[test]
fn brushes_preserve_hits_seed_and_cut_intervals() {
    for mode in [0., 1., 2.] {
        let (stroke, points) = line(1, 0., &[300000, 700000], mode);
        assert!(!stroke.hit(50., 10., 1.));
        assert_eq!(points, line(1, 0., &[300000, 700000], mode).1);
        assert!(!points.is_empty());
        assert!(
            points
                .as_chunks::<18>()
                .0
                .iter()
                .all(|row| row[10] == -1.25 && row[4] <= 2. && (row[0] < 31. || row[0] > 69.))
        );
        assert!(line(1, 0., &[0, 1000000], mode).1.is_empty());
    }
}

#[test]
fn tap_can_be_rendered_selected_and_erased() {
    let mut ink = Ink::default();
    let (dot, data) = Stroke::build(
        1,
        &[1., 1.],
        &[],
        &[
            0., 0., 8., 8., 8., 8., 0., 0., 0., 0., 1., 2., 0., 0., 0., -1., 1.,
        ],
    )
    .unwrap();
    assert_eq!(data.len(), 18);
    ink.set(1, dot);
    assert_eq!(ink.hit(1., 1., 1.), 1);
    assert_eq!(ink.erase(&[1., 1., 1., 1.], 6., 1.), [1, 0, 1000000]);
}

/// 旧笔迹没有种子也必须稳定，稀疏和密集直线只要弧长相同就应生成相同的压力和复描。
#[test]
fn styled_ink_resamples_by_arc_length() {
    for mode in [1., 2.] {
        let mut options = [
            0., 0., 100., 20., 100., 20., 0., 1., 0., 0., 1., 2., 0., 0., mode, 42., 1.,
        ];
        let sparse = [0., 10., 100., 10.];
        let draw = |xy: &[f64], style: &[f64]| Stroke::build(1, xy, &[], style).unwrap().1;
        let original = draw(&sparse, &options);
        assert_eq!(original, line(1, 0., &[], mode).1);
        assert!(
            original
                .as_chunks::<18>()
                .0
                .iter()
                .all(|p| (p[1] - 10.).abs() < 2. && p[0] > -3. && p[0] < 103.)
        );
        if mode == 1. {
            assert_eq!(original[0], 0.);
            assert!(
                original
                    .as_chunks::<18>()
                    .0
                    .iter()
                    .all(|p| p[4] == 2. && p[15] == 1.)
            );
            let last = &original[original.len() - 18..];
            assert_eq!(last[0] + last[2], 100.);
        } else {
            options[15] = -1.;
            let fallback = draw(&sparse, &options);
            assert_ne!(original, fallback);
            assert_eq!(fallback, draw(&sparse, &options));
            assert!(original.as_chunks::<18>().0.iter().any(|p| p[15] < 1.));
            options[12] = 8.;
            options[13] = 6.;
            assert!(
                draw(&sparse, &options)
                    .as_chunks::<18>()
                    .0
                    .iter()
                    .all(|p| p[4] == 2. && p[15] == 1.)
            );
        }
    }
}

/// 局部弧长不能受屏幕拉伸影响，完全擦净或空记录都不再进入命中候选。
#[test]
fn ink_resize_and_invalid_input() {
    let mut ink = Ink::default();
    let style = [
        10., 10., 200., 40., 100., 20., 0., 1., 0., 0., 1., 2., 0., 0., 0., 0., 1.,
    ];
    let xy = [0., 10., 100., 10.];
    let build = |points: &[f64], cuts: &[u32]| Stroke::build(2, points, cuts, &style);
    assert!(build(&[], &[]).is_err());
    assert!(build(&[f64::NAN, 1.], &[]).is_err());
    assert!(build(&xy, &[1, 2, 3]).is_err());
    assert!(build(&xy, &[123, 122]).is_err());
    ink.set(2, build(&xy, &[]).unwrap().0);
    assert_eq!(
        ink.erase(&[110., 10., 110., 50.], 18., 1.),
        [2, 450000, 550000]
    );
    ink.set(2, build(&xy, &[500000, 1000000, 0, 500000]).unwrap().0);
    assert!(ink.query(Rect([0., 0., 500., 500.]), 20.).is_empty());
}
