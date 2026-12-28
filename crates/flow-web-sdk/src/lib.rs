//! 暴露给浏览器的 WASM SDK。
//!
//! `FlowSdk` 类直接把 JavaScript 对象解析为节点类型和文档操作，并转发到正在
//! 运行的 Flow Studio 实例。SDK 本身不持有第二份图数据，`getGraph()` 始终读取
//! 画布使用的同一份文档和场景。

#![cfg(target_family = "wasm")]

use flow_browser_gpui::web_bridge;
use flow_browser_gpui::{AddNodeRequest, NodeTypeDefinition, UpdateNodeRequest};
use std::collections::BTreeMap;

use flow_core::NodeKind;
use flow_ui_render::NodeRenderSpec;
use js_sys::JSON as JsJson;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::prelude::*;

/// 保证 SDK 的导出符号被主 WASM 模块链接进来。
pub fn ensure_linked() {
    std::hint::black_box(());
}

/// 暴露给 JavaScript 的流程编辑 SDK。
#[wasm_bindgen]
pub struct FlowSdk;

#[wasm_bindgen]
impl FlowSdk {
    /// 创建一个 SDK 句柄。它始终操作当前页面中的 Flow Studio 实例。
    #[wasm_bindgen(constructor)]
    pub fn new() -> FlowSdk {
        FlowSdk
    }

    /// Flow Studio 是否已经完成初始化并登记桥接器。
    #[wasm_bindgen(js_name = isReady)]
    pub fn is_ready(&self) -> bool {
        web_bridge::is_ready()
    }

    /// 登记浏览器已经读取的图片字节，返回后即可被模板 `renderSpec` 引用。
    ///
    /// `key` 是转换层生成的内容地址（不是 URL），`mime` 仅作为格式嗅探的
    /// fallback。相对地址、HTTP(S)、blob 和 data URL 都在浏览器侧解析与读取。
    #[wasm_bindgen(js_name = registerImageAsset)]
    pub fn register_image_asset(&self, key: &str, mime: &str, bytes: &[u8]) -> Result<(), JsValue> {
        let key = key.to_owned();
        let mime = mime.to_owned();
        let bytes = bytes.to_vec();
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_register_image_asset(&key, &mime, &bytes)
        }))
    }
    /// 注册节点类型。`key` 是之后 `addNode({ type })` 使用的类型名。
    #[wasm_bindgen(js_name = defineNodeType)]
    pub fn define_node_type(&self, key: &str, definition: JsValue) -> Result<(), JsValue> {
        let input: NodeTypeInput = parse_input(definition, "节点类型定义")?;
        let definition = build_type_definition(input).map_err(js_error)?;
        let key = key.to_owned();
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_define_node_type(&key, definition)
        }))
    }

    /// 添加节点并返回脚本可见的节点 id。
    ///
    /// 可选的 `id` 未提供时会自动生成 `node-1` 形式的别名。`type` 必须是已经
    /// 注册的节点类型；省略时使用内置的 `action` 类型。
    #[wasm_bindgen(js_name = addNode)]
    pub fn add_node(&self, node: JsValue) -> Result<String, JsValue> {
        let input: AddNodeInput = parse_input(node, "节点参数")?;
        let request = AddNodeRequest {
            id: input.id,
            type_key: input.type_key,
            title: input.title,
            detail: input.detail,
            x: input.x,
            y: input.y,
            width: input.width,
            height: input.height,
            ports: input.ports,
            props: input.props,
            render_spec: input.render_spec,
        };
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_add_node(request)
        }))
    }

    /// 添加有向边并返回 `e<数字>` 形式的边 id。
    #[wasm_bindgen(js_name = addEdge)]
    pub fn add_edge(&self, edge: JsValue) -> Result<String, JsValue> {
        let input: AddEdgeInput = parse_input(edge, "边参数")?;
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_add_edge(
                &input.source,
                &input.target,
                input.source_port.as_deref(),
                input.target_port.as_deref(),
                input.label,
            )
        }))
    }

    /// 局部更新节点的标题、详情、位置或尺寸。
    #[wasm_bindgen(js_name = updateNode)]
    pub fn update_node(&self, id: &str, patch: JsValue) -> Result<bool, JsValue> {
        let input: UpdateNodeInput = parse_input(patch, "节点更新参数")?;
        let request = UpdateNodeRequest {
            title: input.title,
            detail: input.detail,
            x: input.x,
            y: input.y,
            width: input.width,
            height: input.height,
            ports: input.ports,
            props: input.props,
            render_spec: input.render_spec,
        };
        let id = id.to_owned();
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_update_node(&id, request)
        }))
    }

    /// 删除节点及其相连的边。节点不存在时返回 `false`。
    #[wasm_bindgen(js_name = removeNode)]
    pub fn remove_node(&self, id: &str) -> Result<bool, JsValue> {
        let id = id.to_owned();
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_remove_node(&id)
        }))
    }

    /// 删除一条边。边不存在时返回 `false`。
    #[wasm_bindgen(js_name = removeEdge)]
    pub fn remove_edge(&self, id: &str) -> Result<bool, JsValue> {
        let id = id.to_owned();
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_remove_edge(&id)
        }))
    }

    /// 清空当前图。节点类型定义和相机保持不变。
    #[wasm_bindgen(js_name = clear)]
    pub fn clear(&self) -> Result<(), JsValue> {
        finish(web_bridge::dispatch(|studio, _| {
            studio.sdk_clear_graph();
            Ok::<(), String>(())
        }))
    }

    /// 选中指定节点。
    #[wasm_bindgen(js_name = selectNode)]
    pub fn select_node(&self, id: &str) -> Result<bool, JsValue> {
        let id = id.to_owned();
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_select_node(&id)
        }))
    }

    /// 选中指定边。
    #[wasm_bindgen(js_name = selectEdge)]
    pub fn select_edge(&self, id: &str) -> Result<bool, JsValue> {
        let id = id.to_owned();
        finish(web_bridge::dispatch(move |studio, _| {
            studio.sdk_select_edge(&id)
        }))
    }

    /// 清除当前选择。
    #[wasm_bindgen(js_name = clearSelection)]
    pub fn clear_selection(&self) -> Result<(), JsValue> {
        finish(web_bridge::dispatch(|studio, _| {
            studio.sdk_clear_selection();
            Ok::<(), String>(())
        }))
    }

    /// 将当前图完整适配到画布视口。
    #[wasm_bindgen(js_name = fitView)]
    pub fn fit_view(&self) -> Result<(), JsValue> {
        finish(web_bridge::dispatch(|studio, _| {
            studio.sdk_fit_view();
            Ok::<(), String>(())
        }))
    }

    /// 按别名或内部 ID 查询单个节点，未找到时返回 null。
    #[wasm_bindgen(js_name = getNode)]
    pub fn get_node(&self, id: &str) -> Result<JsValue, JsValue> {
        let json =
            web_bridge::read_graph(|studio| studio.sdk_get_node_json(id)).map_err(js_error)?;
        JsJson::parse(&json)
    }

    #[wasm_bindgen(js_name = getNodeType)]
    pub fn get_node_type(&self, key: &str) -> Result<JsValue, JsValue> {
        let json =
            web_bridge::read(|studio| studio.sdk_get_node_type_json(key)).map_err(js_error)?;
        JsJson::parse(&json)
    }

    /// 返回当前图的节点、边、节点类型、选择和视口快照。
    #[wasm_bindgen(js_name = getGraph)]
    pub fn get_graph(&self) -> Result<JsValue, JsValue> {
        let json =
            web_bridge::read_graph(|studio| studio.sdk_get_graph_json()).map_err(js_error)?;
        JsJson::parse(&json).map_err(|error| js_error(format!("无法解析图状态 JSON：{error:?}")))
    }

    #[wasm_bindgen(js_name=exportDocumentJson)]
    pub fn export_document_json(&self) -> Result<String, JsValue> {
        web_bridge::read_graph(|s| s.export_document())
            .map_err(js_error)?
            .map_err(js_error)
    }

    #[wasm_bindgen(js_name=exportDraftJson)]
    pub fn export_draft_json(&self) -> Result<String, JsValue> {
        web_bridge::read_graph(|s| s.encode_board(true))
            .map_err(js_error)?
            .map_err(js_error)
    }

    #[wasm_bindgen(js_name=restoreDraft)]
    pub fn restore_draft(&self, text: &str) -> Result<bool, JsValue> {
        finish(web_bridge::dispatch(|s, _| s.restore_draft(text)))
    }

    #[wasm_bindgen(js_name=exportDocument)]
    pub fn export_document(&self) -> Result<JsValue, JsValue> {
        JsJson::parse(&self.export_document_json()?)
    }
    #[wasm_bindgen(js_name=importDocument)]
    pub fn import_document(&self, value: JsValue) -> Result<(), JsValue> {
        let text = if let Some(t) = value.as_string() {
            t
        } else {
            JsJson::stringify(&value)?
                .as_string()
                .ok_or_else(|| js_error("需要画布 JSON"))?
        };
        finish(web_bridge::dispatch(move |s, _| s.import_document(&text)))
    }

    #[wasm_bindgen(js_name=getHistory)]
    pub fn get_history(&self) -> Result<JsValue, JsValue> {
        JsJson::parse(&web_bridge::read(|s| s.history_state()).map_err(js_error)?)
    }

    pub fn undo(&self) -> Result<bool, JsValue> {
        web_bridge::dispatch(|s, _| s.history_step(false)).map_err(js_error)
    }
    pub fn redo(&self) -> Result<bool, JsValue> {
        web_bridge::dispatch(|s, _| s.history_step(true)).map_err(js_error)
    }

    #[wasm_bindgen(js_name=copySelection)]
    pub fn copy_selection(&self) -> Result<bool, JsValue> {
        web_bridge::dispatch(|s, _| s.copy_selection(false)).map_err(js_error)
    }
    #[wasm_bindgen(js_name=cutSelection)]
    pub fn cut_selection(&self) -> Result<bool, JsValue> {
        web_bridge::dispatch(|s, _| s.copy_selection(true)).map_err(js_error)
    }
    #[wasm_bindgen(js_name=paste)]
    pub fn paste(&self) -> Result<bool, JsValue> {
        finish(web_bridge::dispatch(|s, _| s.paste_selection()))
    }

    #[wasm_bindgen(js_name=beginBatch)]
    pub fn begin_batch(&self) -> Result<(), JsValue> {
        finish(web_bridge::dispatch(|s, _| s.begin_batch()))
    }

    #[wasm_bindgen(js_name=endBatch)]
    pub fn end_batch(&self, accept: bool) -> Result<(), JsValue> {
        finish(web_bridge::dispatch(|s, _| s.finish_batch(accept)))
    }

    /// 开始当前画布的逐帧录制，返回浏览器单调时钟上的起始毫秒。
    #[wasm_bindgen(js_name = startPerformanceRecording)]
    pub fn start_performance_recording(&self) -> Result<f64, JsValue> {
        web_bridge::read(|studio| studio.start_performance_recording())
            .map_err(js_error)?
            .map_err(js_error)
    }

    /// 取走尚未读取的批次。stop 为 true 时同时结束录制。
    #[wasm_bindgen(js_name = drainPerformanceRecording)]
    pub fn drain_performance_recording(&self, stop: bool) -> Result<JsValue, JsValue> {
        let json = web_bridge::read(|studio| studio.drain_performance_recording(stop))
            .map_err(js_error)?
            .map_err(js_error)?;
        JsJson::parse(&json)
    }

    /// 返回最近一帧的 FPS、绘制拆分、视口裁剪和场景同步耗时。
    /// 该快照由 Rust 自身计时，可用于性能面板和自动化基准。
    #[wasm_bindgen(js_name = getPerformance)]
    pub fn get_performance(&self) -> Result<JsValue, JsValue> {
        let json =
            web_bridge::read(|studio| studio.sdk_get_performance_json()).map_err(js_error)?;
        JsJson::parse(&json).map_err(|error| js_error(format!("无法解析性能快照 JSON：{error:?}")))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NodeTypeInput {
    ports: Option<Vec<flow_core::Port>>,
    base_kind: Option<String>,
    template: Option<String>,
    badge: Option<String>,
    category: Option<String>,
    accent: Option<ColorInput>,
    tint: Option<ColorInput>,
    width: Option<f32>,
    height: Option<f32>,
    default_title: Option<String>,
    default_detail: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddNodeInput {
    id: Option<String>,
    #[serde(rename = "type")]
    type_key: Option<String>,
    title: Option<String>,
    detail: Option<String>,
    x: Option<f32>,
    y: Option<f32>,
    width: Option<f32>,
    height: Option<f32>,
    ports: Option<Vec<flow_core::Port>>,
    props: Option<BTreeMap<String, String>>,
    render_spec: Option<NodeRenderSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddEdgeInput {
    source_port: Option<String>,
    target_port: Option<String>,
    source: String,
    target: String,
    label: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateNodeInput {
    title: Option<String>,
    detail: Option<String>,
    x: Option<f32>,
    y: Option<f32>,
    width: Option<f32>,
    height: Option<f32>,
    ports: Option<Vec<flow_core::Port>>,
    props: Option<BTreeMap<String, String>>,
    render_spec: Option<NodeRenderSpec>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ColorInput {
    Text(String),
    Number(f64),
}

fn parse_input<T: DeserializeOwned>(value: JsValue, name: &str) -> Result<T, JsValue> {
    if value.is_null() || value.is_undefined() {
        return Err(js_error(format!("{name}必须是对象")));
    }
    let serialized = JsJson::stringify(&value)
        .map_err(|_| js_error(format!("无法序列化{name}，请传入普通 JavaScript 对象")))?;
    let text = serialized
        .as_string()
        .ok_or_else(|| js_error(format!("{name}必须是对象")))?;
    serde_json::from_str(&text).map_err(|error| js_error(format!("{name}格式无效：{error}")))
}

fn build_type_definition(input: NodeTypeInput) -> Result<NodeTypeDefinition, String> {
    let base_kind = match input.base_kind.as_deref() {
        Some(name) => parse_kind(name)?,
        None => NodeKind::Action,
    };
    let mut definition = NodeTypeDefinition::builtin(base_kind);
    definition.ports = input.ports;
    if let Some(template) = input.template {
        definition.template = Some(template);
    }
    if let Some(badge) = input.badge {
        definition.badge = Some(badge);
    }
    if let Some(category) = input.category {
        definition.category = Some(category);
    }
    if let Some(accent) = input.accent {
        definition.accent = Some(parse_color(accent, "accent")?);
    }
    if let Some(tint) = input.tint {
        definition.tint = Some(parse_color(tint, "tint")?);
    }
    if let Some(width) = input.width {
        definition.width = width;
    }
    if let Some(height) = input.height {
        definition.height = height;
    }
    if let Some(title) = input.default_title {
        definition.default_title = Some(title);
    }
    if let Some(detail) = input.default_detail {
        definition.default_detail = Some(detail);
    }
    Ok(definition)
}

fn parse_kind(name: &str) -> Result<NodeKind, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "trigger" => Ok(NodeKind::Trigger),
        "action" => Ok(NodeKind::Action),
        "ai" => Ok(NodeKind::Ai),
        "logic" => Ok(NodeKind::Logic),
        "output" => Ok(NodeKind::Output),
        "note" => Ok(NodeKind::Note),
        _ => Err(format!(
            "未知的 baseKind `{name}`，可选值为 trigger、action、ai、logic、output、note"
        )),
    }
}

fn parse_color(color: ColorInput, field: &str) -> Result<u32, String> {
    let value = match color {
        ColorInput::Number(number) => {
            if number.is_finite() && number.fract() == 0.0 && (0.0..=16_777_215.0).contains(&number)
            {
                number as u32
            } else {
                return Err(format!(
                    "颜色 `{field}` 必须是 `#RRGGBB` 字符串或 0 到 0xFFFFFF 的整数"
                ));
            }
        }
        ColorInput::Text(text) => {
            let trimmed = text.trim();
            let hex = trimmed
                .strip_prefix('#')
                .or_else(|| trimmed.strip_prefix("0x"))
                .or_else(|| trimmed.strip_prefix("0X"))
                .unwrap_or(trimmed);
            if hex.len() != 6 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(format!(
                    "颜色 `{field}` 必须是 `#RRGGBB` 字符串或 0 到 0xFFFFFF 的整数"
                ));
            }
            u32::from_str_radix(hex, 16)
                .map_err(|_| format!("颜色 `{field}` 的十六进制格式无效"))?
        }
    };
    Ok(value)
}

fn finish<T>(result: Result<Result<T, String>, String>) -> Result<T, JsValue> {
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(message)) | Err(message) => Err(js_error(message)),
    }
}

fn js_error(message: impl Into<String>) -> JsValue {
    js_sys::Error::new(&message.into()).into()
}
