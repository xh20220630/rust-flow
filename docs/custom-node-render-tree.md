# React Flow 风格自定义节点渲染（VNode + Rust 布局）

这是当前推荐的自定义节点写法。节点类型提供一个 `render({ data })` 函数，返回
DOM 树形状的 VNode；浏览器只执行 renderer、读取图片资源，**布局、文本换行、
重排和重绘全部由 Rust/GPUI 完成**。旧的 HTML/CSS 模板测量路径仍保留用于兼容，
见 [自定义节点模板渲染](custom-node-templates.md)。

## 写法

```js
const MediaCard = ({ data }) => ({
  type: "div",
  props: {
    style: {
      display: "flex",
      flexDirection: "column",
      width: "100%",
      height: "100%",
      padding: 12,
      backgroundColor: "#ffffff",
      border: "1px solid #dbe2ee",
      borderRadius: 18,
    },
  },
  children: [
    {
      type: "img",
      props: {
        src: data.image, // 相对/HTTP(S)/blob/data URL，浏览器读取并登记 assetId
        style: { width: "100%", height: 104, objectFit: "cover", borderRadius: 11 },
      },
    },
    {
      type: "div",
      props: {
        style: {
          flex: 1,
          display: "flex",
          flexDirection: "column",
          justifyContent: "center",
          gap: 3,
          padding: "8px 4px 0",
        },
      },
      children: [
        {
          type: "span",
          props: { style: { fontSize: 10, lineHeight: "14px", color: "#5b6b8c" } },
          children: [data.stage],
        },
        {
          type: "span",
          props: { style: { fontSize: 16, lineHeight: "22px", color: "#14213d" } },
          children: [data.title],
        },
        {
          type: "span",
          props: { style: { fontSize: 11, lineHeight: "16px", color: "#65728a" } },
          children: [data.detail],
        },
      ],
    },
  ],
});

sdk.defineNodeType("image-capture", {
  baseKind: "trigger",
  width: 304,
  height: 212,
  render: MediaCard,
});

const id = await sdk.addNode({
  id: "capture",
  type: "image-capture",
  x: 40,
  y: 220,
  data: { image: "/capture.png", stage: "01 · 图像采集", title: "采集图片", detail: "…" },
});
```

节点实例的写法和 React Flow 的 `nodes` 一致：`{ id, type, position, data }` 对应到
本 SDK 的 `{ id, type, x, y, data }`。节点类型定义对应 `nodeTypes`。

### VNode 契约

- 元素：`{ type, props?: { style?, src?, alt?, children? }, children? }`。
  `type` 支持 `div`、`span`、`p`、`section`、`article`、`header`、`footer`、`img`。
- 文本：children 里的字符串或数字。文本是块级行盒子，默认撑满父容器内容宽度并
  在其中换行。子节点优先取顶层 `children`，否则取 `props.children`；也支持数组。
- 每个子节点拥有自己的 `props.style`，样式名使用 **React CSSProperties 的 camelCase**
  （`backgroundColor`、`borderRadius`、`flexDirection`、`fontSize`…）。`className`、
  外部 CSS、`position`/`absolute`、`transform`、`opacity`、`boxShadow`、`overflow`、
  hover/animation 等暂不支持；遇到不支持项会报错，不会静默降级。
- `render(context)` 收到 `{ id, type, data, width, height }`，可以同步或返回 Promise。
  它只负责计算 VNode；不接收 `window`、不读取 DOM 尺寸，也不在浏览器里排版。
- `data` 在当前版本是字符串到字符串的对象（每个值最多 4096 字符），`addNode` 的
  `data` 与 `props` 是别名。`updateNode(id, { data })` 对 data 做浅合并；也可以同时
  更新 `title`/`detail`/`width`/`height`/`x`/`y`。`data.title` / `data.detail` 存在时
  会同步到 Inspector 使用的 legacy 标题/详情字段。
- 使用 renderer 的 `sdk.addNode()` 与 `sdk.updateNode()` 返回 Promise；内置节点和
  旧模板节点的调用方式保持同步/原样。renderer 注册表是页面级（类似 `nodeTypes`），
  多次 `FlowSDK.create()` 返回的句柄共享同一批 renderer 和图数据。

### 图片

`<img src={data.image}>` 中的 `src` 接受相对地址、HTTP(S)、blob 或 data URL。
浏览器端 [`flow-dom.js`](../web/flow-dom.js) 的 `resolveImageAsset` 负责 `img.decode()`、
读取字节、把浏览器可解而 GPUI 不直接支持的格式转成 PNG，并以 SHA-256 内容哈希
调用 `sdk.registerImageAsset`。渲染树里只传 `assetId`。跨域地址需要 CORS；绝对
HTTP(S) 地址会自动使用 `crossOrigin = "anonymous"`。

示例第一张卡片使用给定的 Google goto 链接所指向的 Lorem Picsum 图片。该链接
会 302 到 `https://picsum.photos/` 的 HTML 首页，不能直接放进 `<img src>`，所以
示例使用同一张照片的最终 CDN 图片地址（Picsum id 1055，WebP，640×360；作者
Neil Thomas / Unsplash）。另外两张卡片使用 [`assets/example-images`](../assets/example-images)
下的本地静态文件，由 Trunk 拷贝后用 `/analyze.png`、`/deliver.png` 引用。

## Rust 布局与重绘

1. [`flow-render.js`](../web/flow-render.js) 执行 renderer，归一化 VNode、解析图片，
   发送 `renderSpec = { version: 2, width, height, tree }`。这里没有 `ops` 或浏览器
   测量的绝对坐标。
2. [`render_tree.rs`](../crates/flow-ui-render/src/render_tree.rs) 校验树、样式、长度、
   颜色、图片 assetId、节点数量（1024）、深度（24）和文本大小（16 KiB）。
3. [`node_layout.rs`](../crates/flow-browser-gpui/src/node_layout.rs) 用 **Taffy** 做
   Flexbox 布局，用 **GPUI 的 `shape_text` + `WrappedLine::size(line_height)`** 量换行后的
   文本高度。文本叶子先按容器宽度算一次，再把实际内容宽度写成 px 复算，使换行
   高度参与父容器布局。
4. [`canvas.rs`](../crates/flow-browser-gpui/src/canvas.rs) 消费 Rust 产出的逻辑坐标画
   圆角背景/边框、`WrappedLine` 和 GPUI 图片。布局结果按节点和渲染 spec 的 `Arc`
   身份缓存在 `PaintResources.tree_layouts`；平移、缩放复用布局，新的 `data`/尺寸
   产生新 spec 才重新布局并重绘。

### 支持的 React CSSProperties 子集

| 类别 | 支持 |
|---|---|
| 布局 | `display: flex/block/none`、`flexDirection: row/column`、`alignItems: flex-start/center/flex-end/stretch`、`justifyContent: flex-start/center/flex-end/space-between/space-around`、`gap`、`flex`（数字简写）、`flexGrow`、`flexShrink`、`flexBasis` |
| 尺寸/间距 | `width`、`height`（数字 px、`Npx`、`N%`、`auto`）；`padding`、`margin`（1–4 个 px 值简写） |
| 外观 | `backgroundColor`/`background`、`border`、`borderWidth`、`borderStyle: solid/none`、`borderColor`、`borderRadius`（1–4 个 px 值）、`objectFit` |
| 文本 | `color`、`fontSize`（px）、`lineHeight`（数字为 React 的无单位倍数，或 `Npx`/`normal`）、`textAlign: left/center/right`、`whiteSpace: normal/nowrap`、`fontWeight: 400/normal`、`boxSizing: border-box` |

颜色支持 `#rgb`/`#rgba`/`#rrggbb`/`#rrggbbaa`、`rgb()`/`rgba()`、`white`、`black`、
`transparent`。字体固定 `IBM Plex Sans` + `Noto Sans SC` 回退、400 字重。布局是
Flexbox 子集，不实现 Grid、absolute/fixed、inline 文本流、overflow 裁剪、阴影、
渐变、滤镜、媒体查询、伪类或动画。

## 示例与验证

- 示例：`/?example=custom-node` 或 `custom-node-example.html`，源码
  [`web/custom-node-example.js`](../web/custom-node-example.js)。三个节点类型共用
  `MediaCard` renderer，节点实例只有 `{ id, type, position, data }`。当前卡片是
  更复杂的 328×304 图形：阶段徽标 + 状态点、远程/本地 hero 图片、强调色图标块 +
  可换行标题、说明文字、`data.tags` 生成的标签 chips、置信度进度条；它们全部是
  嵌套 VNode 子节点和各自的 React 风格 `style`。
- `node web/tests/custom-node-example-smoke.mjs`：真实无头 Chrome 验证初始三张图片
  卡片、两条连线与选中；随后把 capture 的 data 标题改长并把节点高度改为 336，
  验证 `render(data)` 重新生成树、Rust 重新布局并把两行标题的高度计入后续子节点
  的位置。初始截图 `target/screenshots/custom-node-example.png`，重排截图
  `target/screenshots/custom-node-example-reflow.png`，截图只作人工检查；门禁断言
  检查图数据、尺寸和 renderer 标记。
- 旧的 HTML/CSS 模板一致性测试 `node web/tests/template-smoke.mjs` 仍然保留并
  通过；它测的是 `flow-dom.js` 的旧测量路径，不是本示例的渲染路径。
