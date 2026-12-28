//! WASM 环境下 JavaScript SDK 与 GPUI 视图之间的线程本地桥接。
//!
//! JavaScript 导出函数在浏览器主线程同步调用；桥接器保存 `AsyncApp` 和
//! `Entity<FlowStudio>`。只有写操作需要唤醒 GPUI 的平台帧循环。

#![cfg(target_family = "wasm")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{AppContext, AsyncApp, Context, Entity};
use wasm_bindgen::JsValue;

use crate::studio::FlowStudio;

/// 监测区跟随 GPUI 的实际布局，数据刷新只更新浏览器面板，不唤醒画布。
pub(crate) struct MonitorSlot {
    element: web_sys::Element,
    bounds: Cell<Option<gpui::Bounds<gpui::Pixels>>>,
}

impl MonitorSlot {
    pub fn find() -> Option<Rc<Self>> {
        let element = web_sys::window()?
            .document()?
            .get_element_by_id("flow-performance")?;
        Some(Rc::new(Self {
            element,
            bounds: Cell::new(None),
        }))
    }

    pub fn place(&self, bounds: gpui::Bounds<gpui::Pixels>) {
        if self.bounds.replace(Some(bounds)) == Some(bounds) {
            return;
        }
        let _ = self.element.set_attribute(
            "style",
            &format!(
                "left:{}px;top:{}px;width:{}px;height:{}px",
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32()
            ),
        );
        let _ = self.element.remove_attribute("hidden");
    }

    pub fn hide(&self) {
        self.bounds.set(None);
        let _ = self.element.set_attribute("hidden", "");
    }
}

#[derive(Clone)]
struct Bridge {
    app: AsyncApp,
    studio: Entity<FlowStudio>,
}

thread_local! {
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
}

/// 在 `FlowStudio` 创建完成时登记桥接器，并通知网页侧 SDK 已就绪。
pub(crate) fn install(app: AsyncApp, studio: Entity<FlowStudio>) {
    BRIDGE.with(|bridge| {
        *bridge.borrow_mut() = Some(Bridge { app, studio });
    });
    notify_web_ready();
}

/// 返回当前页面是否已经登记了可用的 Flow Studio 实例。
pub fn is_ready() -> bool {
    BRIDGE.with(|bridge| bridge.borrow().is_some())
}

fn current() -> Result<Bridge, String> {
    BRIDGE
        .with(|bridge| bridge.borrow().clone())
        .ok_or_else(|| "Flow Studio 尚未就绪，请等待 flow-studio-ready 事件".to_owned())
}

/// 轮询性能或读取节点不应触发额外一帧。
pub fn read<R>(query: impl FnOnce(&FlowStudio) -> R) -> Result<R, String> {
    let Bridge { app, studio } = current()?;
    Ok(app.read_entity(&studio, |studio, _| query(studio)))
}

/// 同一帧内读取坐标时也要看到最后一次移动，不额外请求重绘。
pub fn read_graph<R>(query: impl FnOnce(&FlowStudio) -> R) -> Result<R, String> {
    let Bridge { mut app, studio } = current()?;
    Ok(app.update_entity(&studio, |studio, _| {
        studio.flush_node_drag();
        query(studio)
    }))
}

/// 在 GPUI 应用上下文中执行一次同步实体更新，然后请求重绘全部窗口。
pub fn dispatch<R>(
    update: impl FnOnce(&mut FlowStudio, &mut Context<FlowStudio>) -> R,
) -> Result<R, String> {
    let Bridge { mut app, studio } = current()?;

    let result = app.update_entity(&studio, |studio, cx| {
        studio.finish_drag();
        let result = update(studio, cx);
        studio.publish_view();
        cx.notify();
        result
    });
    // `refresh` 会立即唤醒已经停靠的平台渲染循环，保证脚本调用后可以及时看到画面。
    app.refresh();
    Ok(result)
}

fn notify_web_ready() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let _ = js_sys::Reflect::set(
        window.as_ref(),
        &JsValue::from_str("__FLOW_STUDIO_READY__"),
        &JsValue::TRUE,
    );
    if let Ok(event) = web_sys::CustomEvent::new("flow-studio-ready") {
        let _ = window.dispatch_event(&event);
    }
}

pub(crate) fn emit(name: &str, detail: serde_json::Value) {
    let Some(window) = web_sys::window() else {
        return;
    };
    if let Ok(event) = web_sys::Event::new("flow-editor-event") {
        let data = serde_json::json!({"name":name,"detail":detail}).to_string();
        if js_sys::Reflect::set(event.as_ref(), &"payload".into(), &data.into()).is_ok() {
            let _ = window.dispatch_event(&event);
        }
    }
}
