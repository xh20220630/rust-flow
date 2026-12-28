//! 世界坐标网格只筛选候选项。精确相交、绘制顺序和端口规则仍由场景决定。

use std::collections::HashMap;

use flow_core::Rect;

const CELL_SIZE: f32 = 384.0;
const MAX_ITEM_CELLS: u64 = 64;

#[derive(Clone, Copy, PartialEq)]
struct Cells {
    min: (i32, i32),
    max: (i32, i32),
}

impl Cells {
    fn for_rect(bounds: Rect) -> Option<Self> {
        let min = bounds.min();
        let max = bounds.max();
        if ![min.x, min.y, max.x, max.y].iter().all(|v| v.is_finite())
            || min.x > max.x
            || min.y > max.y
        {
            return None;
        }
        let cell = |v: f32| (v / CELL_SIZE).floor() as i32;
        Some(Self {
            min: (cell(min.x), cell(min.y)),
            max: (cell(max.x), cell(max.y)),
        })
    }

    fn count(self) -> u64 {
        let width = self.max.0.abs_diff(self.min.0) as u64 + 1;
        let height = self.max.1.abs_diff(self.min.1) as u64 + 1;
        width.saturating_mul(height)
    }

    fn keys(self) -> impl Iterator<Item = (i32, i32)> {
        (self.min.1..=self.max.1).flat_map(move |y| (self.min.0..=self.max.0).map(move |x| (x, y)))
    }

    fn for_item(bounds: Rect) -> Option<Self> {
        Self::for_rect(bounds).filter(|cells| cells.count() <= MAX_ITEM_CELLS)
    }
}

#[derive(Clone, Default)]
pub(super) struct SpatialIndex {
    buckets: HashMap<(i32, i32), Vec<usize>>,
    // 超长边只存一次，避免两个远端节点之间的空白占满网格。
    oversized: Vec<usize>,
}

impl SpatialIndex {
    pub fn insert(&mut self, slot: usize, bounds: Rect) {
        self.insert_cells(slot, Cells::for_item(bounds));
    }

    fn insert_cells(&mut self, slot: usize, cells: Option<Cells>) {
        if let Some(cells) = cells {
            for key in cells.keys() {
                self.buckets.entry(key).or_default().push(slot);
            }
        } else {
            self.oversized.push(slot);
        }
    }

    pub fn update(&mut self, slot: usize, old: Rect, new: Rect) {
        let old = Cells::for_item(old);
        let new = Cells::for_item(new);
        if old == new {
            return;
        }
        if let Some(cells) = old {
            for key in cells.keys() {
                if let Some(bucket) = self.buckets.get_mut(&key) {
                    bucket.retain(|&i| i != slot);
                    if bucket.is_empty() {
                        self.buckets.remove(&key);
                    }
                }
            }
        } else {
            self.oversized.retain(|&i| i != slot);
        }
        self.insert_cells(slot, new);
    }

    pub fn query<'a, T>(
        &self,
        items: &'a [T],
        rect: Rect,
    ) -> impl DoubleEndedIterator<Item = &'a T> + use<'a, T> {
        // 小图和全景视图直接遍历连续数组，避免构建、排序接近全图大小的候选集。
        let limit = items.len() / 2;
        let cells = Cells::for_rect(rect).filter(|cells| {
            items.len() >= 128
                && self.oversized.len() < limit
                && cells.count() <= (self.buckets.len() / 4).max(1) as u64
        });
        let mut slots = Vec::new();
        let mut scan = items;
        if let Some(cells) = cells {
            slots.extend_from_slice(&self.oversized);
            for key in cells.keys() {
                if let Some(bucket) = self.buckets.get(&key) {
                    slots.extend_from_slice(bucket);
                    if slots.len() >= limit {
                        break;
                    }
                }
            }
            if slots.len() < limit {
                // 数组位置就是文档顺序。移动后桶内顺序会变化，跨格对象也可能重复出现。
                slots.sort_unstable();
                slots.dedup();
                scan = &[];
            } else {
                slots.clear();
            }
        }
        slots.into_iter().map(|i| &items[i]).chain(scan)
    }
}
