# flow-design

供 Rust 应用嵌入的流程图与白板绘制引擎。调用方管理窗口、输入、字体和 GPU 表面。引擎不启动 Flow Studio，不读取用户草稿，也不需要安装 Node.js 或 GPUI。

## 作为本地依赖

将发行包解压至项目的 `vendor` 目录，添加以下依赖。若直接使用源码仓库，将路径改为其中的 `crates/flow-design`。

```toml
[dependencies]
flow-design = { path = "vendor/flow-design-0.1.0/flow-design" }
```

| 用途 | Cargo 选项 | 主要接口 |
| --- | --- | --- |
| 后台、导入器或算法 | `default-features = false` | `Document`、`NodeId`、`Port`、`route_ports` |
| 自定义 UI | 默认 `scene` | `SceneCache`、`Viewport`、`Selection`、`HitTarget` |
| 原生 GPU 或浏览器 WebGPU | `features = ["wgpu"]` | `FlowRenderer`、`Frame`、`sprites`、`wgpu` |

## 最小示例

```rust
use flow_design::{Document, NodeKind, Point, SceneCache, Size, Theme};

fn main() {
    let mut doc = Document::new();
    let size = Size::new(160., 64.);
    let a = doc.add_node(NodeKind::Trigger, "Start", "", Point::ZERO, size);
    let b = doc.add_node(NodeKind::Action, "Run", "", Point::new(240., 0.), size);
    doc.add_edge(a, b, None).unwrap();

    let mut scene = SceneCache::new();
    scene.sync(&doc, &Theme::default());
    assert_eq!(scene.nodes().count(), 2);
}
```

完整的坐标转换、命中和移动见 `flow-design` 包内的 `examples/embed.rs`。文档或主题变更后应重新调用 `sync`。平移和缩放只需更新视口。

## 嵌入已有的 wgpu 应用

启用 `wgpu` 特性，建议直接使用 `flow_design::wgpu` 导出的版本。宿主在初始化时创建一次 `FlowRenderer::new(&device, &queue, format)`，后续帧重复使用它。下面的函数接受宿主已经取得的纹理视图。

```rust
use flow_design::{Document, FlowRenderer, Frame, FrameStats, SceneCache, Size, Viewport, wgpu};

fn draw(
    renderer: &mut FlowRenderer,
    graph: &Document,
    scene: &SceneCache,
    target: &wgpu::TextureView,
    viewport: Viewport,
    logical_size: Size,
    scale: f32,
) -> Result<FrameStats, String> {
    renderer.render(graph, scene, Frame {
        target, viewport, logical_size, scale, selected: None,
    })
}
```

基础绘制入口清空目标并提交绘制，宿主负责呈现。复杂文字、图片和 VNode 需实现 `ContentSource` 并使用 `render_with_content`。白板的 `sprites::SpriteLayer` 接收已经栅格化的图形。拖拽工具、文件对话框和 Excalidraw 编辑界面属于宿主。Rust 的 `wasm32-unknown-unknown` 构建由宿主负责初始化浏览器设备和 JS 绑定。

许可证为 Apache-2.0。
