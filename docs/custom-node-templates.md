# 自定义节点模板渲染（第一版）

> 状态：第一版已实现，范围如下。  
> 已确定方向：调用方用 DOM 结构声明节点外观，转换层将其变成受控的渲染描述，由现有 Rust/GPUI 画布绘制。
>
> 实现入口：[`web/flow-dom.js`](../web/flow-dom.js)、[`flow-ui-render/template.rs`](../crates/flow-ui-render/src/template.rs)、[`canvas.rs`](../crates/flow-browser-gpui/src/canvas.rs)。  
> 真实浏览器冒烟测试：[`template-smoke.mjs`](../web/tests/template-smoke.mjs)（先 `trunk build`，再 `node web/tests/template-smoke.mjs`）。  
> 注意：这是保留兼容的旧 HTML/CSS 模板测量路径；当前推荐写法是 [React Flow 风格 VNode renderer](custom-node-render-tree.md)，示例 `/?example=custom-node` 已使用新路径。旧路径的真实浏览器用例是 [`template-smoke.mjs`](../web/tests/template-smoke.mjs)。

## 1. 目标和边界

目前节点外观由 `NodeTypeDefinition` 的 `badge`、`category`、`accent`、`tint`、尺寸等字段决定，[`NodeVisual`](../crates/flow-ui-render/src/scene.rs) 和 [`paint_node`](../crates/flow-browser-gpui/src/canvas.rs) 都按内置卡片写死。调用方可以添加节点，但不能改变卡片的内部结构和绘制方式。

本方案要支持：

- 调用方用原生 DOM 结构和 CSS 思维书写节点模板，包括元素节点、文本节点和 `<img>`；
- 模板注册一次，可被多个节点类型和节点实例复用；
- 模板里的文字、图片等由每个节点的数据填充；
- 最终由 Rust 画布绘制，保留现有节点命中、选中、拖拽、缩放、端口和边路由；
- 对明确声明的 DOM/CSS 子集，DOM 预览与画布渲染保持一致的布局、颜色、文字排版和绘制顺序。

不把“任意 HTML/CSS 都与浏览器逐像素一致”作为承诺。渲染器不执行脚本，不支持表单交互、事件、媒体、滚动或 CSS 动画。若以后需要任意 DOM/CSS 的高保真呈现，应另行设计 DOM 浮层或栅格化路径，不复用本方案的受控子集。

本文所说的“一致”是：

- 浏览器通过真实 DOM 和 CSS 算出最终布局，转换层读取结果，Rust 不重新实现一套 CSS/Flexbox；
- Rust 只执行已经解析好的绘制描述，因此相同输入得到相同几何、颜色、字体属性、图层顺序和裁剪范围；
- 文本抗锯齿和字形栅格化可能因浏览器与 GPUI 的栅格器不同而有细小像素差异。是否允许、允许多少，由视觉回归测试明确规定，不笼统称为像素级一致。

## 2. 总体结构

```text
调用方：<template> + CSS + props schema
                    │
                    ▼ 浏览器（隐藏测量容器 + Shadow DOM 隔离）
              DOM 模板校验、样式和布局求值
                    │
                    ▼ 转换层
            NodeRenderSpec（纯数据，不含 DOM/HTML/CSS）
                    │
                    ▼ WASM 校验 NodeRenderSpec，绑定到节点视觉
     NodeVisual → SceneCache → canvas paint
                    │
                    ▼
               GPUI GPU 画布
```

两个重要约束：

1. **Rust 不解析 HTML/CSS，也不实现 Flexbox。** 浏览器已经算出了盒模型、换行、基线、间距，转换层只读取 `getComputedStyle()`、布局盒和文本行，把它们变成有限类型的图元。
2. **DOM 不是持久文档，也不是第二份图数据。** 模板的 DOM 只用于定义、测量和预览。Document 只保存模板标识和节点的字符串 props；`NodeRenderSpec` 是 FlowStudio/SceneCache 的派生缓存，不进入 Document。页面里的 DOM 元素不会直接成为画布节点。

## 3. 模板和数据模型

### 3.1 模板

模板是一个独立的注册项，包含：

- 固定的模板标识；
- 原始 DOM 结构和作用域样式；
- 可选的 props schema，例如 `title: string`、`detail: string`；
- 资源依赖，例如字体和图片；
- 浏览器侧模板表；Rust 只收到 `NodeTypeDefinition.template` 的键名和每个节点经校验的 `NodeRenderSpec`。

节点类型通过模板标识引用模板：

```js
await sdk.defineNodeTemplate("llm-card", {
  source: document.querySelector("#llm-card"),
  props: {
    title: { type: "string", default: "New prompt" },
    detail: { type: "string", default: "Model and temperature" },
  },
});

sdk.defineNodeType("llm", {
  baseKind: "ai",
  width: 280,
  height: 104,
  template: "llm-card",
});
```

节点尺寸仍由节点类型定义。模板的根盒子填满该尺寸，不靠模板内容撑开节点，避免影响现有的节点 bounds、端口位置、边路由和命中区域。

模板内容有模板级默认值；节点实例的 props 覆盖默认值。数据由 Document 持有，模板 DOM 和 JS 函数不进入文档。`badge`、`category`、`accent`、`tint` 等内置卡片样式在有模板的节点类型上不再参与绘制，避免出现两套样式来源。

### 3.2 节点实例

模板节点实例至少需要表达：

- 节点 id、位置、尺寸和类型；
- 模板标识；
- 模板声明的 props 值；
- 当前内容对应的渲染描述版本。

“用 DOM 结构定义样式”和“让每个节点填不同内容”是两件事：前者是模板，后者是实例 props。V1 已实现字符串 props；数字、布尔、资源引用和条件显示留待后续。

### 3.3 模板里的 DOM 示例

```html
<template id="llm-card">
  <style>
    .card {
      display: flex;
      gap: 12px;
      box-sizing: border-box;
      width: 100%;
      height: 100%;
      padding: 16px;
      background: #ffffff;
      border: 1px solid #e0e4ed;
      border-radius: 14px;
      font-family: "IBM Plex Sans";
    }
    .cover { width: 64px; height: 64px; object-fit: cover; border-radius: 8px; }
    .copy { flex: 1; min-width: 0; display: flex; flex-direction: column; justify-content: center; }
    .title { font-size: 14px; line-height: 20px; color: #1a1d29; }
    .detail { font-size: 12px; line-height: 18px; color: #7b8397; }
  </style>
  <div class="card">
    <img class="cover" src="data:image/png;base64,...">
    <div class="copy">
      <div class="title" data-flow-bind="title">New prompt</div>
      <div class="detail" data-flow-bind="detail">Model and temperature</div>
    </div>
  </div>
</template>
```

`data-flow-bind="title"` 表示该元素的文本内容由节点的 `props.title` 填充。裸文本节点作为静态文本；文字绑定只支持纯文本，不解释其中的 HTML。`img` 的 `src` 可以是相对地址、协议相对地址、绝对 HTTP(S) URL、blob 或 data URL；浏览器转换层会读取字节并登记为内容寻址图片资源（跨域地址需要 CORS）。完整示例见冒烟测试和自定义节点示例。

`defineNodeTemplate` 接收 `<template>`、HTML 字符串、Element 或 DocumentFragment；它需要访问浏览器 DOM，因此是异步的。`defineNodeType` 和现有同步 `addNode` 的契约保持不变。模板节点的添加/更新通过转换层新增的异步入口完成，底层仍调用 WASM 的文档操作：

```js
const id = await sdk.addTemplateNode({
  type: "llm",
  props: { title: "Draft reply", detail: "Claude · Support tone" },
  x: 370,
  y: 100,
});

await sdk.updateTemplateNode(id, { props: { title: "Draft reply v2" } });
```

这些入口由 [`flow-sdk.js`](../web/flow-sdk.js) 装饰在 WASM `FlowSdk` 实例上。V1 中模板节点只能通过新入口创建和更新：`addNode` 发现节点类型关联了模板但没有 `renderSpec` 会报错；`updateNode` 也只接受已重新测量、成对提交的 `props + renderSpec`。Inspector 中直接编辑模板节点 props 的交互链路尚未接入，移动位置等不改变外观的操作仍可直接调用 `updateNode`。

## 4. V1 支持的 DOM/CSS 子集

转换层使用真实浏览器做解析和布局，所以作者可以使用选择器、继承、简写属性等浏览器自身支持的能力，但最终计算样式必须落在白名单内。未支持的属性在模板定义/测量阶段直接报错，带出元素路径和属性名；不能忽略或近似替代。

V1 已实现以下子集。标签和属性在 `defineNodeTemplate` 时检查；最终计算样式在每次测量节点时检查并把第一个不支持的元素路径/属性作为错误抛出，不静默忽略。

| 类别 | 已支持内容 |
|---|---|
| 元素 | `div`、`span`、`p`、`img`、`br`、裸文本节点；注释忽略。其他元素（`section`、`button`、`svg` 等）在定义时报错 |
| 盒布局 | 非 `img` 元素可用 `display: block` / `flex` / `inline` / `inline-block` / `none`；`flex-direction`、`flex-wrap`、`flex`、`flex-grow/shrink/basis`、`gap`、`align-items`、`align-self`、`justify-content`、`order: 0`、`padding`、`margin`、尺寸约束。基础重置使用 `box-sizing: border-box`，浏览器负责全部布局 |
| 绘制 | sRGB 纯色背景；**四边宽度、样式、颜色一致**的实线边框；每角 px 圆角；`overflow: hidden`/`clip`（仅限无圆角元素）；`visibility` 只能是 `visible`。`opacity` 不是 V1 能力（只能为 1） |
| 文本 | 字体族第一项必须是 `IBM Plex Sans`，中文由自动回退的 `Noto Sans SC` 渲染；`font-size` px；`font-weight` 仅 400；由浏览器算出位置和行高的换行文本；`color`；`text-align`；`white-space: normal` / `nowrap`；`letter-spacing` 和 `word-spacing` 仅 normal/0；不支持文字装饰、阴影和变换 |
| 图片 | `<img>` 的显式尺寸、`object-fit`（fill/contain/cover/none/scale-down）、`border-radius`；`src` 支持相对地址、协议相对地址、绝对 HTTP(S) URL、blob 和 data URL；浏览器读取后按内容哈希登记为 `assetId`，GPUI 不直接解码的格式（如 SVG/AVIF）由浏览器栅格化为 PNG；图片自身不能带边框或背景色（放到外层容器） |

其他 V1 边界：

- `display: inline` 的非图片元素只能负责纯文本样式/换行，不能有背景、边框或圆角；
- 模板 `<style>` 不允许 `@` 规则、`url()`、伪元素、`:hover`/`:focus`/`:active` 等交互伪类；
- 不支持 `transform` / `translate` / `rotate` / `scale`、`position: relative/absolute/fixed/sticky`、`z-index` 堆叠上下文、祖先 `overflow` 圆角裁剪、渐变、阴影、滤镜、混合模式、`clip-path`、表单控件、`<video>`、`<canvas>`、`<iframe>`、滚动容器、外部 CSS 和网络字体；外链 `<img>` 需要服务器允许 CORS，且不支持占位图或失败重试；
- `title` / `detail` 仍是节点的普通字段。模板声明同名 props 时，`addTemplateNode` / `updateTemplateNode` 会让它们保持同步。

这些限制是为了让 Rust 的绘制描述保持简单、可验证；后续按需扩展，不能先接受再静默丢弃。

## 5. 浏览器测量与文本

1. 模板在惰性 `<template>` 中解析，`<style>` 在 `defineNodeTemplate` 时被提取并静态检查；模板内容不会插入当前页面。`data-flow-bind` 的初始纯文本作为 schema 未写默认值时的 fallback。
2. 每次 `addTemplateNode` / `updateTemplateNode` 都用真实 props 克隆模板，放入新建的隐藏 Shadow DOM 容器：`width`/`height` 是节点尺寸（fixed），基础重置来自 [`FLOW_TEMPLATE_BASE_CSS`](../web/flow-dom.js)。测量结束时整个容器从页面移除；DOM 不持久化。
3. [`flow-dom.js`](../web/flow-dom.js) 用 `FontFace` 加载站点随附的 `IBM Plex Sans`（拉丁主字体）与 `Noto Sans SC`（中文回退），等待 `document.fonts.ready`。每个 `<img>` 先由浏览器 `.decode()`，再按 `currentSrc` 读取字节（相对、HTTP(S)、blob、data 地址，跨域需要 CORS）；字节按 SHA-256 生成稳定的 `assetId` 并调用 `sdk.registerImageAsset` 登记，GPUI 不直接支持的格式会由浏览器转换为 PNG。
4. 浏览器负责布局、换行、基线、字体回退和图片 `object-fit`。转换器读取 `getComputedStyle()`、元素 border box 和 `Range.getClientRects()`，把 `div > img + 文本` 转成 `rect`、`image`、每个行片段一个 `text` 图元。同一行内不同颜色/字号来自不同文本节点时会产生多个 `text` 图元，各自保留测量得到的 x/y。
5. 所有坐标以节点根部左上角为原点，单位是流程单位（zoom=1 时等于 CSS px）。节点移动、画布平移和缩放只改变绘制时的视口变换。

文本没有再次交由 Rust 断行：Rust 收到的每个 `text` 图元已经是浏览器决定的一行内容，`bounds.y`/`bounds.height` 来自该行的 `Range` 矩形，换行只可能在 props 或尺寸改变后由下一次浏览器测量产生。Rust 用 GPUI 的 shaped line 按缩放后的字号栅格化，因此 `2×` 缩放会重新栅格化文字，不经过位图抽样。

`props` 变化时，转换层以新 props 重新运行测量并把新 `NodeRenderSpec` 与 props 一起提交；移动节点位置或相机变化不触发测量。测量失败不会留下半成品节点，因为 `addNode` / `updateNode` 的文档操作在完整转换和 Rust 校验之后才发生。

DOM 模板、GPUI 和 wgpu 按顺序使用 IBM Plex Sans、Noto Sans SC、Noto Sans Arabic 和 Noto Sans Hebrew。样式白名单要求 `font-family` 第一项为 `IBM Plex Sans` 且 `font-weight` 为 400，字间距和词间距只接受 normal 或 0。

## 6. NodeRenderSpec（第一版）

转换层输出的是限定的纯数据，不是 HTML/CSS，也不是平台相关的 Skia/GPUI 对象；定义见 [`flow-ui-render/src/template.rs`](../crates/flow-ui-render/src/template.rs)：

```text
NodeRenderSpec {
  version: 1,
  width, height,          // 流程单位；必须与节点 bounds 的尺寸一致
  ops: RenderNode[],      // 根级图元按绘制顺序排列
}

RenderNode =
  | { kind: "group", bounds, clip, children }          // 只保留子树裁剪
  | { kind: "rect", bounds, radii, fill, stroke }      // fill 可为 null；stroke 为 { width, color }
  | { kind: "image", bounds, radii, assetId, fit }     // assetId 指向已登记的图片资源
  | { kind: "text", bounds, text, fontSize, fontWeight, color }
```

- `bounds` 是相对于节点左上角的 `{x,y,width,height}`；`radii` 顺序为左上、右上、右下、左下。颜色是各通道 0..1 的 sRGB `{r,g,b,a}`。
- `group` 在 `clip: true` 时把子树裁剪到其 bounds；它没有 opacity，V1 的文本/矩形不能使用 `opacity`。
- `text` 是浏览器量好的**一行**文本，不包含换行符；`fontWeight` V1 只能是 400。
- 没有实现 `Path` 图元，也没有渐变、阴影或多层背景。
- `NodeRenderSpec::validate` 限制版本、图元数量（4096）、嵌套深度（24）、文本长度（16 KiB）、颜色范围和坐标范围。`image.assetId` 必须已经通过 `sdk.registerImageAsset(key, mime, bytes)` 登记（资源字节最多 32 MiB，ID 为内容哈希）；`NodeRenderSpec` 本身不携带 URL 或像素。Rust 解析后的 `Arc<NodeRenderSpec>` 在场景里共享，不逐帧解释 JavaScript 对象。

`NodeVisual` 已经扩展为：

```text
NodeContentVisual =
  | BuiltinCard                      // 继续使用现有内置卡片字段和 paint_node
  | Template(Arc<NodeRenderSpec>)    // 自定义模板内容
```

`SceneCache::sync_with_renders(document, theme, renders)` 给节点附加模板内容；原来的 `sync()` 保持兼容内置路径。`Document` 保存模板键和 props，`FlowStudio` 保存 `node_renders` 与 `image_sources` 两个派生缓存。移动节点或改变相机只会改变绘制变换，不重建模板内容；props/模板/尺寸变化由文档 revision 或 `touch_node` 触发场景重建。

`paint_node` 对模板节点增加独立分支：编辑器自己的选中光环、端口、悬停反馈仍由 `flow-browser-gpui` 绘制，模板只负责节点内容。画布端的模板图元包括圆角四边形（`PaintQuad` + 四角 `Corners<Pixels>`）、GPUI `paint_image`（`ObjectFit` + 圆角）、缓存 shaped line 文字，以及递归的 `ContentMask` 裁剪组。

## 7. 一致性验证

[`web/tests/template-smoke.mjs`](../web/tests/template-smoke.mjs) 用本机无头 Chrome + DevTools Protocol 实际执行 `trunk build` 的产物（先 `trunk build`，再 `node web/tests/template-smoke.mjs`）：

- 定义 `template`，注册节点类型，创建、读取、更新模板节点；
- 捕获 `addNode` / `updateNode` 传入的 `NodeRenderSpec`，断言 `div > img + title + detail` 的顺序、矩形、圆角、边框、图片拟合和文字坐标等；
- 直接调用普通 `addNode` 无法绕过模板测量；
- 被禁止的 `transform` 创建失败且不留下半成品；
- 三行长文本经 props 更新重新测量为一行；
- 图片 `src` 地址矩阵：相对地址、根绝对地址、完整绝对 URL、协议相对 URL、blob、data URL、带 CORS 的跨域 URL 和同源 SVG。前七者得到同一个内容寻址 `assetId`，SVG 由浏览器栅格化为 PNG 后登记；无 CORS 的跨域地址给出明确错误并阻止节点创建；
- title-only 更新、尺寸更新后的重新测量，以及禁止绕过测量的 raw `updateNode`；
- 把窗口调到节点 `fitView` 后恰好 1× 的尺寸（740×448，DPR=1），保存画布截图，再用相同模板、同一份基础重置和 IBM Plex Sans 字体渲染真实 DOM 预览并截图；
- 截图保存在 `target/screenshots/`：`template-smoke-before.png`、`template-smoke-after.png`、`template-smoke-wrap.png`、`template-parity-canvas.png`、`template-parity-dom-preview.png`。

2026-12-26 本机无头 Chrome（DPR=1）的第一版结果：DOM 预览测得的图片盒 `(17,17,64,64)`、标题和详情起点 x=93 与 `NodeRenderSpec` 一致；1× 截图比较中文字暗色像素包围盒相同，整张 280×104 对照的平均每通道绝对差约为 0.8/255，差异集中在文本抗锯齿和图片 `cover` 重采样，圆角边界的抗锯齿也略有差异。冒烟测试会在浏览器内解码两张截图并执行门禁：平均每通道绝对差 ≤ 2/255，且任一通道差 > 64 的像素不超过总数的 1%；本轮实测值为 0.806 和 89/29120（约 0.31%）。这只是 V1 已测子集的门禁，不代表任意 CSS 的无条件浏览器一致性。

尚未完成：0.5×/2× 对照、缺图/占位、中文与 emoji 的系统化对齐验证、粗体字重、真实硬件 GPU 帧时间，以及 Inspector 触发重新测量的完整链路。Grida 的 htmlcss 工程把 Chromium 作为 oracle、按属性建 fixture 和严格门禁，方法值得继续借鉴；其自身支持范围也说明一致性需要长期维护。

## 8. 第一版已实现

1. `NodeRenderSpec` 及验证：`Group`（裁剪）、`Rect`（四角圆角、填充、统一实线边框）、`Image`（内容寻址的 `assetId`、圆角、`ImageFit`）、`Text`（浏览器量好的单行、字号/颜色）。
2. Rust 节点数据：`NodeTemplateBinding { template, props }`，节点 revision 规则、`set_node_template`、`touch_node`；`NodeTypeDefinition.template`。
3. 浏览器转换层 [`flow-dom.js`](../web/flow-dom.js)：输入 `<template>`/HTML/Element/DocumentFragment，styles 白名单、`data-flow-bind`、props schema、Shadow DOM 测量、文本拆行、图片解码等待、清理。
4. JS SDK 门面：`sdk.defineNodeTemplate(key, {source, props?})`、`sdk.addTemplateNode({type, props?, title?, detail?, x?, y?, width?, height?, id?})`、`sdk.updateTemplateNode(id, {props?, title?, detail?, width?, height?, x?, y?})`。方法是异步的；`FlowSDK.create()` 返回装饰后的 WASM 实例。底层仍是扩展后的同步 `addNode`/`updateNode`，并增加 `template` / `props` / `renderSpec` 字段校验。模板转换层内部还会调用低层 `sdk.registerImageAsset(key, mime, bytes)` 写入内容寻址图片表。
5. 画布：`paint_template_node` 与 `paint_template_op` 绘制四种图元；模板内容与内置卡片并存，现有内置路径和交互 chrome 保留。
6. 查询：`getGraph()` 节点新增 `template`、`props`；`nodeTypes[]` 新增 `template`。
7. 验证：Rust 单元测试覆盖 JSON round-trip、图元校验、props 限制、图片资源 ID 校验与格式嗅探、尺寸匹配、文档 revision、场景内容分支；真实 Chrome 冒烟测试覆盖创建/更新/长文本重新测量/错误路径/title 与 props 同步/尺寸改变后根盒子重排/图片 `src` 地址矩阵与 CORS 拒绝/1× DOM 对照与像素门禁。

## 9. 已知边界与后续

- **Inspector 未接入**：目前只有通过 SDK 的 `addTemplateNode` / `updateTemplateNode` 才能修改模板节点的 props 与生成新 spec；Rust 侧 `updateNode` 对模板节点的 `title`/`detail` / `width`/`height` 修改会要求同时带着 `renderSpec` 并报错，位置 `x`/`y` 仍可单独修改。Inspector 若直接改 title 需要先设计 Rust → JS 的重新测量通知。
- **图片来源与占位**：支持相对地址、协议相对地址、绝对 HTTP(S) URL、blob 和 data URL；跨域 `<img>` 必须由服务器提供 CORS 权限，浏览器不允许网页脚本读取没有 CORS 的跨域像素，因此不能由 Rust 绕过。GPUI 不直接解码的格式（如 SVG、AVIF）先由浏览器栅格化为 PNG 再登记。转换层会在创建节点前等待并登记图片内容，失败会阻止节点创建；没有占位图、失败重试或后台换图后的自动重新测量。图片资源表随 FlowStudio 会话保留，`clear()` 不释放旧资源，目前没有容量淘汰。图片由 GPUI 的图片资产系统异步解码，首帧未解码完成时该图片暂不绘制，解码完成后由资产系统订阅重绘触发下一帧。
- Noto 字体使用 OFL 许可，见 `assets/fonts/OFL-NotoSansSC.txt` 和 `assets/fonts/OFL-NotoSansArabic-Hebrew.txt`。
- **同名模板覆盖语义**：`defineNodeTemplate` 覆盖浏览器模板表中的定义后，只影响之后新添加的节点或下一次 `updateTemplateNode`；已有节点保留旧 `NodeRenderSpec`，没有自动迁移。模板版本管理尚未实现。
- **裁剪**：`overflow: hidden/clip` 只能用于无圆角元素（V1 不支持圆角裁剪）；没有 `opacity`、`position`、transform、渐变、阴影、滤镜、滚动和动画。
- **DOM 预览仅供参考**：实现导出 `FLOW_TEMPLATE_BASE_CSS` 供预览复用同一重置；没有产品内置预览 UI，测试用 `iframe srcdoc` 验证。DOM 预览中的高精度字体抗锯齿与 GPUI 的栅格器仍可能略有不同。
- **仅浏览器**：`flow-dom.js` 依赖浏览器 DOM/CSS 引擎；原生桌面宿主没有对应测量层，也不支持这些 SDK 模板方法。后续若需要原生模板，可以让转换在浏览器/构建侧离线发生，再给 Rust 提供 `NodeRenderSpec`，但那不是 V1 的范围。
- **JSON 手动约定**：目前没有生成 TypeScript 声明文件；`NodeRenderSpec` 的字段形状由转换器和 Rust serde 类型共同约定，由成熟 smoke test 防止漂移。

## 参考

- [现有 Web SDK 文档](web-sdk.md)
- [现有渲染架构](rendering-architecture.md)
- [模板转换层](../web/flow-dom.js)
- [模板冒烟测试](../web/tests/template-smoke.mjs)
- [Grida 的自定义模板入口](https://github.com/gridaco/grida/blob/main/editor/grida-canvas-react/renderer.tsx)
- [Grida 的 HTML/CSS 嵌入渲染器](https://github.com/gridaco/nothing/blob/main/docs/wg/feat-2d/htmlcss.md)
- [Grida 对 HTML/CSS 与 Chromium 一致性的评估](https://github.com/gridaco/nothing/blob/main/docs/wg/consolidation/web-renderer-adoption.md)
