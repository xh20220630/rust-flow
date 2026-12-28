# Flow Studio 画布文件与编辑操作

「画布文件」菜单管理可编辑的整个文档。右侧性能面板导出的 JSON 只记录性能样本，不能用作画布存档。

## 使用方法

1. 打开「画布文件 → 查看画布结构」，预览当前画布，下载 [JSON Schema](../web/flow-document.schema.json) 或[分支示例](examples/branch.flow.json)。
2. 选择「导入画布」并打开示例。图中包含一个判断节点，两条分支分别从 `yes` 和 `no` 输出。点「端口」可以调整当前节点的端口。
3. 用「导出画布 JSON」生成 `.flow.json` 文件。预览中省略的图片字节和长内容会写入文件。
4. 需要回到导入前的画布时，执行撤销。解析、版本或关联检查失败会保留原图。

| 操作 | 浏览器快捷键 | 效果 |
| --- | --- | --- |
| 打开文件 | Ctrl + O | 校验并替换整张画布 |
| 导出文件 | Ctrl + Shift + S | 下载含资源的 JSON 文件 |
| 保存到本机 | Ctrl + S | 更新本工作区的手动存档和草稿 |
| 撤销 / 重做 | Ctrl + Z / Ctrl + Shift + Z 或 Ctrl + Y | 一次节点拖动、一次粘贴或一个批次各算一步 |
| 复制 / 剪切 / 粘贴 | Ctrl + C / X / V | 复制选中节点及其内部连线，粘贴时重建 ID 并错开位置 |

macOS 也可使用 Command。剪贴板属于当前画布，切换整张画布会清空它。桌面版使用 Ctrl + O 和 Ctrl + S 通过系统文件对话框打开和保存文件。

## 画布结构 v1

文件是 UTF-8 JSON。最小有效画布如下。

```json
{
  "format": "flow-studio",
  "version": 1,
  "viewport": { "x": 0, "y": 0, "zoom": 1 },
  "nodes": [],
  "edges": []
}
```

| 字段 | 约定 |
| --- | --- |
| `format`、`version` | 固定为 `flow-studio` 和整数 `1`。遇到不支持的版本时拒绝导入 |
| `viewport` | `x`、`y` 是画布内的平移量，`zoom` 是 0.05 至 3 的缩放倍率。屏幕坐标等于世界坐标乘倍率再加平移量 |
| `nodes` | 按绘制顺序保存节点。必填 `id`、`kind`、`title`、`detail`、`position`、`size`、`ports`。宽高为 40 至 2000，位置为节点左上角的世界坐标 |
| `edges` | 每项包含 `id`、`source`、`sourcePort`、`target`、`targetPort`，可带 `label`。两个端点引用节点数字 ID |
| `nodeTypes` | 可选。键为类型名，值为类型定义，包括基础类别、尺寸、默认端口、样式和模板名。未提供的内置类别使用内置定义 |
| `assets` | 可选。键为图片资源 ID，值为原始文件字节的标准 Base64 编码。每张图片最大 32 MiB，同一资源只写入一次 |
| `selection` | 可选。`nodes` 和 `edges` 分别是选中的节点和边的数字 ID 数组 |

节点和连线各自使用唯一正整数 ID。SDK 允许用 `n2`、`e3` 引用对应的内部 ID。自定义节点可同时提供 `alias` 和 `type`，前者是 SDK 的字符串别名，后者引用已登记的类型。`n` 加数字保留给对应的内部节点。节点的 `style` 可覆盖徽标、类别和颜色，文件中的 `accent` 和 `tint` 使用 RGB 整数。

### 端口与连线

```json
{
  "id": "yes",
  "direction": "output",
  "side": "right",
  "offset": 0.3,
  "dataType": "feedback",
  "maxConnections": 1
}
```

端口 ID 在节点内唯一。`direction` 为 `input` 或 `output`。`side` 为 `top`、`right`、`bottom` 或 `left`，`offset` 在 0 到 1 之间。左右边从上向下计量，上下边从左向右计量。数据类型为空或 `any` 时匹配任意类型，双方指定具体类型时要求相同。连接上限可省略，指定时须为正整数。

触发器只能输出，输出节点只能输入，备注不能连接。已有连线占用的端口不能直接删除、改名或改成不兼容的类型。画布、SDK 和导入器共用 `flow-core` 的校验规则。相同端口对重复连线会复用已有边，文件中重复声明同一连接则报错。不同端口对可连接同一组节点。

### 自定义节点和资源

`template` 保存模板名与字符串属性 `props`。`renderSpec` 保存版本 1 的 DOM 测量指令 `ops` 或版本 2 的声明式 `tree`。图片通过 `assetId` 引用 `assets`。内置压力卡片使用 `stressCard` 索引恢复共享模板。导入不执行脚本，也不重新下载图片。已有内容可直接显示，修改动态数据或创建同类型的新实例前，宿主需要重新注册相应的 JavaScript renderer 或 DOM 模板。

JSON Schema 描述字段、取值范围及绘制树。Rust 还检查 ID 唯一性、端口归属与容量、图片引用、模板尺寸和选区引用。加载先建立独立的临时文档，再一次性替换正在编辑的画布。撤销历史、性能样本、页面布局和 GPU 缓存均不写入文件。

## Web SDK

```js
const sdk = await FlowSDK.create()
const off = sdk.on("document:change", ({ action, revision }) => {
  console.log(action, revision)
})
const original = sdk.exportDocumentJson()
const sample = await fetch("/branch.flow.json").then(response => response.json())
sdk.importDocument(sample)
sdk.applyBatch([
  { op: "updateNode", args: ["n2", { title: "需要转人工吗？" }] },
  { op: "updateNode", args: ["n3", { x: 660, y: 60 }] }
])
sdk.undo()
sdk.redo()
console.log(sdk.getHistory(), sdk.exportDocument())
sdk.importDocument(original)
await Promise.resolve()
off()
```

`sdk.exportDocument()` 返回普通对象，`sdk.exportDocumentJson()` 返回 JSON 文本。`sdk.importDocument()` 接受以上任一形式。`getGraph()` 提供面向查询的快照，其中不包含完整绘制树和图片内容。

批次支持 `addNode`、`updateNode`、`removeNode`、`addEdge`、`removeEdge`、`clear` 的同步参数，失败会撤回整个批次。涉及异步图片或 renderer 的操作应在批次外完成。多个同向端口时，调用 `addEdge` 需指定 `sourcePort` 或 `targetPort`。

### 事件

`sdk.on(name, callback)` 返回退订函数，也支持 `sdk.once(name, callback)` 和 `sdk.off(name, callback)`。回调在当前同步调用栈退出后运行，能安全调用 SDK。`sdk.free()` 会移除本实例订阅。

| 事件 | 内容 |
| --- | --- |
| `document:change` | `action`、`revision`、`temporary`、`canUndo`、`canRedo`。批次、导入、粘贴、撤销和重做以整次操作通知 |
| `selection:change` | 选中的节点别名与边 ID 数组 |
| `viewport:change` | 当前 `x`、`y`、`zoom` |
| `node:click`、`node:add`、`node:update`、`edge:click` | 对象 ID |
| `node:drag`、`node:remove`、`edge:remove` | 受影响的节点或边 ID 数组，拖动在松手时通知 |
| `edge:connect` | 边 ID、起点、终点和两端的端口 ID |

## 存档和恢复

- 浏览器在文档、选区或视口停止变化约 500 毫秒后把草稿写入 IndexedDB。重新打开相同来源和工作区会恢复草稿。关闭页面前可用「保存到本机」确保更新手动存档。
- `await sdk.save()` 同时保存手动存档和草稿。`await sdk.restore()` 从手动存档恢复，找不到存档时返回 `false`。自动保存不会覆盖手动存档。
- `?workspace=名字` 使用独立工作区。示例页及 `?persist=0` 禁用自动读写，手动存档仍由调用者控制。不同浏览器、域名、端口和用户配置之间不会同步。清理站点数据会清掉本地存档，长期保留或迁移请导出文件。
- 压力测试使用临时画布和单独的历史。返回时恢复原画布，临时画布可导出文件。历史只保留当前会话最近 100 步，单纯平移、缩放和改变选区不占用撤销步骤。
