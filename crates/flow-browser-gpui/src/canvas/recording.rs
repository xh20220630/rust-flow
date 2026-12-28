use super::{CanvasSnapshot, PaintStats};
use crate::perf_time::now_ms;
use serde::Serialize;
use std::cell::RefCell;

// 浏览器通常每秒取走一批。页面挂起或消费者中断时限制 WASM 缓冲区，并报告缺失量。
const BATCH_LIMIT: usize = 4096;

#[derive(Default)]
pub(crate) struct Recorder(RefCell<Option<Session>>);

struct Session {
    start: f64,
    has_interaction: bool,
    sync_ms: f32,
    batch: Batch,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Batch {
    frames: Vec<Frame>,
    events: Vec<Event>,
    dropped_frames: usize,
    dropped_events: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    t_ms: f64,
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_zoom: Option<f32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Frame {
    t_ms: f64,
    action: &'static str,
    interval_ms: Option<f32>,
    paint_ms: f32,
    grid_ms: f32,
    edges_ms: f32,
    edge_build_ms: f32,
    edge_submit_ms: f32,
    nodes_ms: f32,
    sync_ms: f32,
    zoom: f32,
    total_nodes: usize,
    total_edges: usize,
    drawn_nodes: usize,
    drawn_edges: usize,
    reused_nodes: usize,
    reused_edges: usize,
    node_batches: usize,
    paths: usize,
    text_lines: usize,
    preview_labels: bool,
}

impl Recorder {
    pub fn start(&self) -> Result<f64, String> {
        let mut recording = self.0.borrow_mut();
        if recording.is_some() {
            return Err("已有性能录制正在进行".into());
        }
        let start = now_ms();
        *recording = Some(Session {
            start,
            has_interaction: false,
            sync_ms: 0.0,
            batch: Batch::default(),
        });
        Ok(start)
    }

    pub fn drain(&self, stop: bool) -> Result<String, String> {
        let mut recording = self.0.borrow_mut();
        let session = recording.as_mut().ok_or("当前没有性能录制")?;
        let json = serde_json::to_string(&session.batch).map_err(|err| err.to_string())?;
        if stop {
            *recording = None;
        } else {
            session.batch.frames.clear();
            session.batch.events.clear();
            session.batch.dropped_frames = 0;
            session.batch.dropped_events = 0;
        }
        Ok(json)
    }

    pub fn mark(&self, action: &'static str) {
        self.event(action, None);
    }

    pub fn wheel_zoom(&self, target: f32) {
        self.event("wheelZoom", Some(target));
    }

    fn event(&self, action: &'static str, target_zoom: Option<f32>) {
        if let Some(session) = self.0.borrow_mut().as_mut() {
            if session.batch.events.len() == BATCH_LIMIT {
                session.batch.dropped_events += 1;
                return;
            }
            session.batch.events.push(Event {
                t_ms: now_ms() - session.start,
                action,
                target_zoom,
            });
        }
    }

    pub fn sync(&self, ms: f32) {
        if let Some(session) = self.0.borrow_mut().as_mut() {
            session.sync_ms += ms;
        }
    }

    pub fn frame(
        &self,
        snapshot: &CanvasSnapshot,
        now: f64,
        interval: Option<f32>,
        stats: &PaintStats,
    ) {
        let mut recording = self.0.borrow_mut();
        let Some(session) = recording.as_mut() else {
            return;
        };
        let sync_ms = std::mem::take(&mut session.sync_ms);
        if session.batch.frames.len() == BATCH_LIMIT {
            session.batch.dropped_frames += 1;
            session.has_interaction = false;
            return;
        }
        let scene = snapshot.scene.last_sync();
        // 录制可能开始于一个手势中间。第一个样本不得跨越录制起点。
        let interval_ms = if session.has_interaction {
            interval
        } else {
            None
        };
        session.has_interaction |= snapshot.interaction.is_some();
        session.batch.frames.push(Frame {
            t_ms: now - session.start,
            action: snapshot.interaction.unwrap_or("paint"),
            interval_ms,
            paint_ms: stats.paint_ms,
            grid_ms: stats.grid_ms,
            edges_ms: stats.edges_ms,
            edge_build_ms: stats.edge_build_ms,
            edge_submit_ms: stats.edge_submit_ms,
            nodes_ms: stats.nodes_ms,
            sync_ms,
            zoom: snapshot.viewport.zoom,
            total_nodes: scene.nodes_total,
            total_edges: scene.edges_total,
            drawn_nodes: stats.visible_nodes,
            drawn_edges: stats.visible_edges,
            reused_nodes: stats.reused_nodes,
            reused_edges: stats.reused_edges,
            node_batches: stats.node_batches,
            paths: stats.paths_built,
            text_lines: stats.text_lines,
            preview_labels: stats.preview_labels,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_events_keep_input_timing_even_when_the_camera_is_clamped() {
        let recorder = Recorder::default();
        recorder.start().unwrap();
        recorder.wheel_zoom(3.0);
        recorder.wheel_zoom(3.0);
        recorder.mark("pointerDown");
        let data: serde_json::Value = serde_json::from_str(&recorder.drain(true).unwrap()).unwrap();
        let events = data["events"].as_array().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0]["action"], "wheelZoom");
        assert_eq!(events[1]["targetZoom"], 3.0);
        assert!(events[1]["tMs"].is_number());
        assert!(events[2].get("targetZoom").is_none());
    }

    #[test]
    fn batches_do_not_overlap_and_overflow_is_reported() {
        let recorder = Recorder::default();
        assert!(recorder.drain(false).is_err());
        recorder.start().unwrap();
        assert!(recorder.start().is_err());
        for _ in 0..=BATCH_LIMIT {
            recorder.mark("pointerDown");
        }
        let first: serde_json::Value =
            serde_json::from_str(&recorder.drain(false).unwrap()).unwrap();
        assert_eq!(first["events"].as_array().unwrap().len(), BATCH_LIMIT);
        assert_eq!(first["droppedEvents"], 1);
        recorder.mark("pointerUp");
        let last: serde_json::Value = serde_json::from_str(&recorder.drain(true).unwrap()).unwrap();
        assert_eq!(last["events"].as_array().unwrap().len(), 1);
        assert_eq!(last["events"][0]["action"], "pointerUp");
        assert_eq!(last["droppedEvents"], 0);
        assert!(recorder.drain(true).is_err());
        assert!(recorder.start().is_ok());
    }
}
