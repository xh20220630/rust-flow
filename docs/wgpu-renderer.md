# Flow Studio 独立 wgpu 画布

启动项目后打开 [wgpu 预览](http://127.0.0.1:8080/?renderer=wgpu)、[图文节点](http://127.0.0.1:8080/?renderer=wgpu&scene=custom) 或[压力图](http://127.0.0.1:8080/?renderer=wgpu&scene=stress)。预览使用独立的 WebGPU 画布。拖动节点、拖空白平移、滚轮缩放，按 F 适应窗口。点击顶部的场景切换按钮会载入对应的原始示例。修改仅保留在本页，返回编辑器不会写入用户草稿。

点击“打开画布”可预览从编辑器导出的 Flow Studio v1 JSON。读取时复用编辑器的格式、端口、引用和资产校验，按当前窗口适配视口，不执行文件中的脚本或请求远程图片。可用 [GPUI 图文示例](http://127.0.0.1:8080/?example=media) 对照相同的三个节点。两个入口的可用区域不同，自动适配的缩放值可能不同。

默认入口仍使用 GPUI。独立页面需要浏览器支持 WebGPU 和安全上下文，在本机可以使用环回地址。两个入口共用 Trunk 构建和 WASM 文件，一次只初始化一种图形后端。

## 如何接入

`flow-render-wgpu` 只依赖 `flow-core`、`flow-ui-render`、`bytemuck` 与 `wgpu`。原生和 Web 宿主可以传入自己创建的设备、队列与单采样颜色纹理。后端不创建窗口或表面，不接管事件循环。设备须支持顶点阶段读取三个只读存储缓冲区。Web 示例见 [src/wgpu_preview.rs](../src/wgpu_preview.rs)。

```rust
use flow_render_wgpu::{FlowRenderer, Frame};

let mut renderer = FlowRenderer::new(&device, &queue, format);
scene.sync_with_renders(&document, &theme, &renders);
let stats = renderer.render_with_content(&document, &scene, Frame {
    target: &view,
    viewport,
    logical_size,
    scale: device_pixel_ratio,
    selected: None,
}, &mut source)?;
```

`source` 实现 `ContentSource`。Web 实现见 [src/wgpu_content.rs](../src/wgpu_content.rs)。它调用 [共享 Taffy 布局](../crates/flow-ui-render/src/node_layout.rs) 和 GPUI 平台文字系统，在同一套字体上测量并整形。宿主把换行边界、基线、字形位图和图片传给 `Painter`。图元在同一批次中按节点和子元素顺序绘制。每次准备图集都会创建新的 `Painter`，`Tile` 只能在该图集中使用。

- VNode v2 支持现有样式协议中的 Flexbox、百分比尺寸、间距、内外边距、独立圆角、描边、文本换行及对齐。v1 模板读取预先测量的图元，支持分组裁剪。
- 图片支持 fill、contain、cover、none、scale-down。动态图片绘制第一帧。图集内同一资源只解码一次，单张图片超过 2046 × 4094 时等比缩小。每次准备的 RGBA 图集最多 2048 × 8192，容量不足时返回错误。
- 100% 缩放使用设备像素比对应的原生字形，其他比例采样高分辨率字形。缩放时复用排版和字形，像素抗锯齿与 GPUI 在某些比例下仍有差异。
- 只需基础卡片的宿主仍可使用 `render` 与旧的 `set_glyph_atlas`，此路径不消费复杂模板。文字、图片或字体在文档之外变化后调用 `invalidate_content`。替换模板时还应调用 `touch_node` 并重新同步场景。

图形数据先经 `Document` 和 `SceneCache` 生成。提交前校验两者来源及修订是否一致。平移或缩放只改变 `Viewport`。修改文档后先同步场景，再调用相应的绘制入口。渲染器清空目标、编码一次绘制通道并提交命令，宿主负责将表面呈现到窗口。纹理格式变化或设备丢失后应重建渲染器。

## GPU 资源和更新规则

| 数据 | 布局和更新方式 |
| --- | --- |
| 相机 | 32 字节的 uniform，含平移量、逻辑尺寸、缩放、单选槽位、曲线分段数及设备像素比 |
| 节点 | 每项 48 字节，保存世界坐标、宽高、圆角和颜色。圆角及选中框使用片元着色器计算 |
| 连线 | 每项 48 字节，包含四个贝塞尔控制点、颜色和线宽。GPU 根据缩放在顶点阶段生成直线或 16/32 段曲线及箭头 |
| 卡片内容 | 每个子图元 96 字节，记录局部位置、圆角、裁剪区域、颜色及纹理坐标，引用父节点或连线槽位 |
| 图集 | 图文路径使用 RGBA8。宿主按字体、字形、字号、亚像素位置和设备比例复用栅格化结果 |

普通拖动根据变更记录和邻接表查找需要更新的槽位，比较几何后合并连续的写入区间。移动节点不会重新生成字形或上传端口。文字、端口定义或布局变化时重建子图元数组。图规模变化、文档或主题切换、字形图集替换和变更历史过期会全量同步。缓冲区按需扩容。

有节点和连线时，一帧提交网格、连线、卡片内容三次绘制调用。缩放低于 18% 时只提交卡片外形，不准备图文。18% 到 50% 之间，内置节点和压力模板显示摘要，普通自定义节点保留原始布局。低于 32% 时连线使用直线。

超过 512 个节点时，从空间索引查询视口和四周 192 个逻辑像素范围内的节点。超出预取区域、切换摘要层级、设备像素比变化会重新准备图元和图集。跨区平移和首次展开大图时仍可能产生较长帧，不能据此承诺每帧都只写相机。

## 验证与适用范围

```powershell
cargo test -p flow-render-wgpu
cargo test -p flow-render-wgpu --test offscreen -- --ignored --nocapture
cargo check --workspace --target wasm32-unknown-unknown
trunk serve --address 127.0.0.1 --port 8080
```

离屏测试需要图形适配器，读取纹理像素验证节点、连线、图片适配与圆角。浏览器还可运行 [图文回归](../web/tests/wgpu-media.mjs) 的 `checkMedia()`，覆盖画布导入、缺图报错、图文拖动、缩放和 v1/v2 混排。浏览器端可在预览页加载 [web/tests/wgpu-smoke.mjs](../web/tests/wgpu-smoke.mjs) 的 `checkWgpu()`，在示例图及压力图上按操作采集 `GPUQueue.writeBuffer` 和 `writeTexture`，完成后恢复原方法。

底栏为最近一帧的写入量。`FrameStats` 还提供样式字节数及是否全量刷新。写入量反映从 CPU 提交的数据，不包含 GPU 处理耗时、缓存命中或实际呈现帧率。

独立预览支持选择、移动单个节点以及平移和缩放。编辑历史、保存和导出仍在默认编辑器中操作。
