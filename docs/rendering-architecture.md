# Flow Studio 渲染架构

本文记录第一版可运行渲染器的设计边界、参考来源、已经实现的部分和下一步。代码入口见 [README](../README.md)。

## 1. 目标与路线

目标是做一个**渲染热路径全部使用 Rust** 的流程图画布：

- 桌面与浏览器 WASM 共用同一套场景与渲染语义；
- 平移、缩放、选择只触发轻量 overlay/相机更新，不重建整张图；
- 修改一个节点时，只重建它和真正依赖它的边；
- 大图只把视口内的可视项送进绘制列表，并允许按缩放级别裁剪文字；
- 业务文档是唯一真源，渲染器不持有编辑器业务状态。

第一版没有直接写独立的 `wgpu` 管线。原因是实际检查 GPUI 0.3 后确认：

- 原生 Windows 的 GPUI 使用自己的 D3D11 渲染器；
- GPUI Web 已经由 `wgpu` 驱动，优先 WebGPU，不可用时回退 WebGL2；
- GPUI 没有把 `Device/Queue/Surface` 公开给应用，直接再创建一个 wgpu surface 会引入双 GPU 上下文和设备共享问题。

默认编辑器沿用 GPUI 绘制。新增的 [flow-render-wgpu](wgpu-renderer.md) 直接读取相同的 `SceneCache` 与文档变更记录，原生端可向离屏纹理绘制，Web 端通过独立入口初始化画布。两个 Web 入口互斥，避免同页重复创建设备。

## 2. 参考了什么

### React Flow

语义和编辑器模型参考 React Flow（xyflow）：

- **视口模型**：`{ x, y, zoom }`，世界点到屏幕点采用 `flow * zoom + pan`；缩放以指针为锚点，平移直接累加到 pan。
- **节点与边分层**：边先画，节点在其上；选中态单独管理，不把选择写回文档。
- **边**：默认从源节点右侧端口到目标节点左侧端口的三次贝塞尔曲线；带控制点、标准箭头和边标签。
- **可见性优化**：对应 `onlyRenderVisibleElements` 的思想，只有 bounds 与视口世界矩形相交的节点/边才进入绘制列表。
- **编辑器操作**：Fit View、Shift 多选、框选、边点击、从输出端口拖拽创建连线、Delete、节点卡片与 Inspector。

React Flow 用 DOM/SVG 承载节点和边，适合广泛的 Web 组件集成；本项目用 Rust/GPU 自绘，因此不再为每个节点创建 DOM 节点。参考的是它的坐标与交互语义，而不是它的 React 实现。

相关文档：

- [React Flow – The Viewport](https://reactflow.dev/learn/concepts/the-viewport)
- [React Flow – Viewport type](https://reactflow.dev/api-reference/types/viewport)
- [React Flow – Performance](https://reactflow.dev/learn/advanced-use/performance)

### Figma

Figma 的公开工程文章介绍了自研 GPU 渲染器：渲染核心独立于应用 UI，可编译到 WASM 供浏览器使用，并持续做 tile 化、GPU 场景提交和 WebGPU 方向的优化。本项目借鉴的是这些结构性原则：

- **保留派生数据而不是每帧重建**：场景是由文档派生出的可视描述；文档、场景、选择和相机分离。
- **增量失效**：以稳定对象 ID + revision 为单位更新，而不是每帧重新处理整张图。
- **视口驱动工作集**：可视性判断在进入绘制前完成；低缩放下隐藏文字和细节。
- **单一绘制提交层**：宿主只把有限类型的图元翻译为 GPU 绘制（quad、路径、文字），不直接在业务逻辑里控制绘制。

Figma 公开的 tile 渲染、复杂混合/遮罩/模糊等能力并不是本阶段目标；当前先用规则流图最常见的图元把闭环跑通。

相关文章：

- [Figma – Building a professional design tool on the web](https://www.figma.com/blog/building-a-professional-design-tool-on-the-web/)
- [Figma – Rendering powered by WebGPU](https://www.figma.com/blog/figma-rendering-powered-by-webgpu/)

## 3. 分层

```text
flow-core
  文档、节点/边、稳定 ID、revision、路由
        │  变更后同步
        ▼
flow-ui-render
  SceneCache（增量场景、bounds、命中）
  Viewport / Selection / Theme
        │  每帧只读快照
        ▼
flow-browser-gpui
  GPUI GPU paint：quad / path / glyph
  事件 → 文档或相机更新，Inspector，压力场景
```

### `flow-core`

- `Document` 是唯一真源；节点/边在有序 `Vec` 中保存，并附带 `HashMap` 索引，`node(id)`/`edge(id)` 是 O(1)。
- 每次视觉修改递增文档和目标对象的修订号。文档保留最近 1024 条变更记录，每份场景持有独立游标。删除会压缩数组并使旧记录失效，复制文档也会建立独立的游标来源。
- 邻接表按节点保留入边和出边 ID，顺序与文档一致。批量删除一次性压缩节点和边并重建索引。
- `NodeKind` 是语义类别（Trigger / Action / AI / Logic / Output / Note），具体颜色由主题解析。
- `CubicRoute` 负责三次贝塞尔采样、保守 bounds、末方向与近似距离；`route_horizontal` 生成 React-Flow 式左右端口曲线。

### `flow-ui-render`

- `SceneCache` 按文档顺序连续存放节点和边，通过 ID 查找数组位置。常规同步从游标开始读取变更，移动或调整大小时只检查相邻边，单独更新标题或样式会跳过连线。
- 删除、日志过期时按当前文档核对全部对象并复用未变项。切换文档或主题时重建场景。多选拖动时两个端点共享的边只更新一次。
- `generation` 只在视觉数据真的变化时递增，供后续 GPU 资源层复用；相机的存在不影响它。
- `visible_nodes` 和 `visible_edges` 使用 384 × 384 流程单位的网格。局部查询取出相交桶，按数组位置排序去重，再检查精确包围盒。跨越超过 64 格的对象单独存放。小图、全景和高密度候选集直接扫描连续数组。
- 节点、端口、框选和连线命中复用网格。节点按绘制逆序命中，边先按容差扩大查询范围，再计算点到曲线的近似距离。连线目标优先匹配输入端口。
- `Selection` 独立于场景和文档；选择变化不触发 `sync`。

### `flow-browser-gpui`

- `canvas.rs` 只负责把可视项变成 GPUI 原语：圆角 quad、圆角 badge、阴影、路径、箭头和 shaped text。
- `with_content_mask` 把画布裁到自身 bounds；HUD 控件使用 `.occlude()`，避免点击缩放按钮时穿透到画布选择节点。
- 内置卡片文字按 0.25px 量化字号，VNode 换行文字按精确字号和换行宽度缓存，避免缩放时误用其他断行结果。两类文字合计最多缓存 4096 项。删除节点或切换场景会移除相应的 VNode 布局。
- 极低缩放下按文档顺序合并横向互不重叠的矩形，减少 GPUI 的图层排序工作。换行、重叠或遇到选中节点即结束当前批次。
- 拖动期间，`canvas/node_layer.rs` 将连续的静态、不透明简绘节点按设备像素对齐后合成 BGRA 纹理。选中节点保留原位次和光环，静态组不跨选中节点。每组至少 512 个节点，最多两张各 4 MiB 的原始纹理，无法合批时回到矩形绘制。投影、裁剪、节点几何或颜色改变会重建对应纹理，结束拖动时通知 GPUI 释放图集资源。
- 工具栏单独使用 GPUI 缓存视图，演示和压力场景切换时更换视图。检查器、缩放控件和实时帧率随画布刷新。
- 画布背景使用自适应间距网格（18–72px），每四条一条主网格。
- 节点细节随缩放分级。低于 18% 时只提交纯色矩形。18% 起，内置卡片和压力图模板显示标题，压力图模板还保留进度条，32% 起显示说明，50% 起恢复完整布局。SDK 自定义模板从 18% 起使用原布局。端口显示与命中共用 28% 阈值。
- 连线在 `zoom < 0.32` 时合并普通边描边，绘制直线并跳过箭头。低于 8% 时普通边再按 1/2 抽样，选中边始终完整绘制。
- 颜色和线宽一致的普通边共享一个 `PathBuilder::stroke`，箭头合为一个 `PathBuilder::fill`。全景下 3768 条边抽样为 1884 条，静止时只提交 1 个路径对象。缩放达到 0.08 后恢复全部边，达到 0.32 后使用贝塞尔和箭头批次。直线先按外扩的画布遮罩裁剪，限制屏外分块范围。
- 拖动节点时，`canvas/edge_layer.rs` 先抽样再拆出移动边。至少 512 条同样式、不透明的普通直线保持静止时，GPUI 缓存视图回放网格和这些边的已分块绘制原语，前景绘制移动边和全部可见节点。视口、缩放因子、尺寸、主题和静态端点序列共同决定是否复用，松手后释放缓存视图。该视图只保留绘制输入，避免跨帧持有 `Arc<SceneCache>`。

## 4. 一帧的生命周期

```text
鼠标/滚轮/快捷键
  ├─ 平移/缩放：改 Viewport → 直接重绘
  ├─ 选择：改 Selection → 直接重绘
  └─ 拖动节点/增删：改 Document → SceneCache::sync
                                        │
                                      generation++
                                        ▼
                              Render::render
                         复制连接/视口/选择快照
                                        ▼
                         canvas prepaint 记录 bounds
                 visible_* → 绘制列表 → GPUI GPU
```

- 画布和场景快照是 `Arc` 共享；`Arc::make_mut` 只在文档变更时取得可写引用，相机和选择变化不 clone 场景。
- 平移缩放只改变 quad/path 的屏幕坐标与相机字段，不触发 `SceneCache::sync`。目前 GPUI 的路径是屏幕坐标，因此边路径在绘制时变换；场景中的贝塞尔控制点、bounds 和失效判断均已缓存。自研 wgpu 后端可以把世界坐标实例常驻 GPU，仅更新相机 uniform。
- `PaintStats` 统计绘制工作量及 CPU 耗时，`PaintResources` 保存场景同步耗时、最近 120 个交互间隔和节点拖动末帧计数。浏览器右栏由 GPUI 分配布局区域，性能页用 `sdk.getPerformance()` 读取 Rust 快照，另从浏览器采集页面内存、JS 堆和主线程长任务。切到检查器时停止轮询，静止时保留最近的交互值。指标定义见[性能监测](performance.md)。

## 5. 当前验证

### 自动测试

`cargo test --workspace` 覆盖：

- 文档增删、非法边拒绝、revision、索引在删除后保持正确；
- 贝塞尔端点、bounds、距离；
- 场景二次同步全复用、移动节点只重建 1 个节点与相邻边、删除时清理相关边；
- 1000 节点/约 1500 边场景中移动节点只重建 1 个节点和其相邻边；
- 视口相机 round-trip、锚点缩放、fit、选择与主题；
- 两个示例文档与扩展压力图的节点/边数量（压力图 2560 节点、3768 边；其中 2048 个 VNode 自定义节点通过校验）。

### CPU 场景微基准

命令：

```powershell
cargo run --release -p flow-ui-render --example scene_bench
```

微基准覆盖 1000、2560 和 10240 个节点，分别测量初始投影、无变更同步、单节点移动、全景与局部裁剪、点击命中和端口悬停。结果见[性能监测](performance.md)。

### 浏览器压力拖动基准（Rust + GPUI/WebGL）

运行 `trunk build` 后执行 `node web/tests/stress-performance.mjs`。脚本在 1440×900 的无头浏览器里切换到 2560 个节点、3768 条边的压力图，拖动首个节点 72 步，记录 rAF 帧间隔和 Rust 绘制、同步耗时。设置 `FLOW_PERF_DETAIL=1` 可测完整卡片。测试口径和结果见[性能监测](performance.md)。

### 浏览器交互回归

通过隔离的无头 Chrome（SwiftShader/WebGL2）实际加载 Trunk 构建并依次验证：

1. 初始演示图（6 节点、6 边）绘制；
2. 点击节点后选择描边和 Inspector 详情正确；
3. 拖动节点后位置字段变化、两条相邻边重新路由，Inspector 显示 `3 built · 9 reused`（1 节点 + 2 边重建）；
4. 选中 `yes` 边后高亮及源/目标信息正确；
5. Fit 重新居中并调整缩放；
6. 切到压力场景（2560 节点、3768 边；2048 个 VNode 自定义样式节点，6 套配色）；
7. 连续放大后视口裁剪生效（29% 时显示 `352 nodes · 514 edges`，文字 LOD 关闭），且画布没有溢出到 header 或遮住 HUD 点击。

截图位于 [docs/images](../docs/images)。需要说明：WebGPU 在无头 SwiftShader 环境不可用，实际运行走的是 GPUI 的 WebGL2 回退路径；没有在真实硬件 GPU 上测 FPS。

## 6. 已知边界与下一阶段

当前版本是可交互的垂直切片，不是 Figma 级渲染器的完成状态。接下来的优先级：

1. **极端分布的空间查询**。重点测量跨越大量网格的长边和节点高度重叠的场景，评估多级空间索引能否减少候选项。
2. **独立 wgpu 后端**。已接入共享 Taffy 布局、GPUI 文字整形、图片与裁剪，按图元顺序实例化绘制。后续可继续优化跨区域平移时的纹理复用。
3. **常驻资源更新**。独立后端已支持相机及拖动的局部写入。继续优化节点增删、文字变化时的子图元分配与大图视口裁剪。
4. **端到端基准**：固定一台基准机，测节点拖动/平移/缩放的输入到呈现延迟、JS/WASM 调度、scene update、draw calls、上传字节与 GPU time；验收目标从 60Hz 到 120Hz。
5. **编辑能力**：已经支持多端口命中、连线、撤销和重做，详见[画布文件与编辑操作](canvas-document.md)。后续可补充键盘移动、富节点内容覆盖层、拖动已有边端点重连、删除/编辑边标签等。
6. **颜色与混合规范**：把主题颜色明确为 sRGB 输入、内部线性或经主题统一转换、输出 sRGB，并记录 alpha 是否预乘的约束；当前 GPUI 转换走其 `Rgba -> Hsla` 路径，独立 wgpu 后端需要显式 shader 约定。

## 7. 关键设计约束

- 不要在每帧的逐图元热路径使用 `dyn Graphics`；`Graphics` 仅保留给简单绘制/导出/测试。
- 不要让业务状态迁入 `SceneCache`；场景必须可从 `Document` 完全重建。
- 选择、hover、拖拽预览等临时状态不应触发布局/场景失效；它们属于 overlay。
- 相机只改 uniform/屏幕变换；不要因为平移缩放而重建节点视觉数据。
- 不要用 GPU 像素读回来做常规命中测试；点击走 CPU 空间查询。
- 画布必须显式裁剪，HUD 控件必须显式遮挡指针事件；否则放大后的节点会溢出画布，控件点击会穿透到画布。
