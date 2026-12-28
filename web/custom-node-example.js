/**
 * Flow Studio「React Flow 风格自定义节点」示例。
 *
 * 打开 /?example=custom-node（或 /custom-node-example.html）时自动运行。
 *
 * 写法：
 *   - 节点类型通过 defineNodeType(key, { render({ data }) { ... } }) 定义；
 *     render 返回 DOM 树形状的 VNode（{ type, props: { style }, children }）。
 *   - 节点实例的字段贴近 React Flow：{ id, type, position, data }。
 *   - 样式用 React CSSProperties 的 camelCase 名称；每个子节点有自己的 style。
 *   - 浏览器只执行 render 和读取图片资源；布局、换行、重排、重绘都在 Rust。
 */

import { compileRenderTree } from "./flow-render.js";

// 原始图片链接：
// https://www.google.com.hk/goto?url=CAESVAHEIkXXFTtt5Eqj9EDFhlU-OeOO43l2zmbZ0MjNCMxcOB2ssyJ-A-d6qE9gYXRhZ4z64_zaBsjOxWYemaEePodGOWQttL9s3EgJpC2R2YmLbFq8lg
// 该 Google goto 链接会 302 到 https://picsum.photos/（那是 HTML 首页，不能
// 直接作为 <img src>）。这里先请求同一服务的固定 seed，取浏览器可用的最终 CDN
// 图片 URL（同一张图使用 WebP，体积更小）；图片作者 Neil Thomas / Unsplash（Picsum photo id 1055）。
const LOREM_IMAGE_SRC =
  "https://fastly.picsum.photos/id/1055/640/360.webp?hmac=YM2DkL-_Hf9NbTiJuCntgE2kuLlF7WqiChDGtipis5U";

const EXAMPLE_IMAGES = {
  capture: LOREM_IMAGE_SRC,
  analyze: "/analyze.png",
  deliver: "/deliver.png",
};

const CHIP_STYLE = {
  fontSize: 9,
  lineHeight: "12px",
  padding: "4px 8px",
  borderRadius: 6,
  backgroundColor: "#f2f6fb",
  color: "#5b6b8c",
  whiteSpace: "nowrap",
};

// 同一个复杂卡片 renderer 供三个节点类型复用。VNode 是纯数据树，不是 HTML
// 字符串；Rust 按这里的 style 运行 Taffy Flexbox 布局，再用 GPUI 绘制。
function MediaCard({ data }) {
  const tags = String(data.tags ?? "")
    .split("|")
    .map((tag) => tag.trim())
    .filter(Boolean);

  return {
    type: "div",
    props: {
      style: {
        display: "flex",
        flexDirection: "column",
        width: "100%",
        height: "100%",
        padding: 14,
        gap: 10,
        backgroundColor: "#ffffff",
        border: "1px solid #d9e2f0",
        borderRadius: 20,
        color: "#172033",
      },
    },
    children: [
      // 顶栏：左侧状态徽标 + 右侧带状态点的就绪状态。
      {
        type: "div",
        props: {
          style: {
            display: "flex",
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 8,
            height: 20,
          },
        },
        children: [
          {
            type: "span",
            props: {
              style: {
                fontSize: 9,
                lineHeight: "12px",
                padding: "4px 9px",
                borderRadius: 999,
                backgroundColor: data.tint,
                color: data.accent,
                whiteSpace: "nowrap",
              },
            },
            children: [data.stage],
          },
          {
            type: "div",
            props: {
              style: { display: "flex", flexDirection: "row", alignItems: "center", gap: 4 },
            },
            children: [
              {
                type: "div",
                props: {
                  style: { width: 6, height: 6, borderRadius: 3, backgroundColor: data.accent },
                },
              },
              {
                type: "span",
                props: {
                  style: {
                    fontSize: 9,
                    lineHeight: "12px",
                    color: "#65728a",
                    whiteSpace: "nowrap",
                  },
                },
                children: [data.status],
              },
            ],
          },
        ],
      },
      // 图片
      {
        type: "img",
        props: {
          src: data.image,
          style: {
            width: "100%",
            height: 118,
            objectFit: "cover",
            borderRadius: 14,
          },
        },
      },
      // 标题行：强调色图标块 + 可换行的标题。
      {
        type: "div",
        props: {
          style: { display: "flex", flexDirection: "row", alignItems: "center", gap: 8 },
        },
        children: [
          {
            type: "div",
            props: {
              style: {
                width: 26,
                height: 26,
                borderRadius: 8,
                backgroundColor: data.tint,
                display: "flex",
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "center",
              },
            },
            children: [
              {
                type: "span",
                props: {
                  style: {
                    fontSize: 9,
                    lineHeight: "12px",
                    color: data.accent,
                    whiteSpace: "nowrap",
                  },
                },
                children: [data.icon],
              },
            ],
          },
          {
            type: "span",
            props: {
              style: { flex: 1, fontSize: 17, lineHeight: "24px", color: "#14213d" },
            },
            children: [data.title],
          },
        ],
      },
      // 说明文字。
      {
        type: "span",
        props: { style: { fontSize: 11, lineHeight: "16px", color: "#65728a" } },
        children: [data.detail],
      },
      // 标签 chips：data.tags 用 | 分隔，renderer 为每个标签生成一个子 VNode。
      {
        type: "div",
        props: {
          style: { display: "flex", flexDirection: "row", alignItems: "center", gap: 6 },
        },
        children: tags.map((tag) => ({
          type: "span",
          props: { style: { ...CHIP_STYLE } },
          children: [tag],
        })),
      },
      // 底部评分区：左右两个文本 + 百分比进度条。
      {
        type: "div",
        props: {
          style: { display: "flex", flexDirection: "column", gap: 4 },
        },
        children: [
          {
            type: "div",
            props: {
              style: {
                display: "flex",
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
              },
            },
            children: [
              {
                type: "span",
                props: {
                  style: {
                    fontSize: 9,
                    lineHeight: "12px",
                    color: "#65728a",
                    whiteSpace: "nowrap",
                  },
                },
                children: ["置信度"],
              },
              {
                type: "span",
                props: {
                  style: {
                    fontSize: 9,
                    lineHeight: "12px",
                    color: data.accent,
                    whiteSpace: "nowrap",
                  },
                },
                children: [data.confidence],
              },
            ],
          },
          {
            type: "div",
            props: {
              style: { height: 5, borderRadius: 999, backgroundColor: "#e7eef8" },
            },
            children: [
              {
                type: "div",
                props: {
                  style: {
                    width: data.progress,
                    height: 5,
                    borderRadius: 999,
                    backgroundColor: data.accent,
                  },
                },
              },
            ],
          },
        ],
      },
    ],
  };
}

// 类似 React Flow 的 nodeTypes：类型定义只放与类型有关的渲染逻辑。
const EXAMPLE_NODE_TYPES = {
  "image-capture": { baseKind: "trigger", width: 328, height: 304, render: MediaCard },
  "image-analyze": { baseKind: "ai", width: 328, height: 304, render: MediaCard },
  "image-deliver": { baseKind: "output", width: 328, height: 304, render: MediaCard },
};

// 类似 React Flow 的 nodes：实例只放 id、type、position 和 data。
const EXAMPLE_NODES = [
  {
    id: "capture",
    type: "image-capture",
    position: { x: 24, y: 180 },
    data: {
      image: EXAMPLE_IMAGES.capture,
      stage: "01 · 图像采集",
      title: "采集图片",
      detail: "从表单上传原始图片，也可以传入远程 URL",
      status: "已就绪",
      icon: "01",
      tags: "JPG|640×360|远程图片",
      confidence: "100%",
      progress: "100%",
      accent: "#2563eb",
      tint: "#eaf2ff",
    },
  },
  {
    id: "analyze",
    type: "image-analyze",
    position: { x: 408, y: 180 },
    data: {
      image: EXAMPLE_IMAGES.analyze,
      stage: "02 · 视觉理解",
      title: "视觉理解",
      detail: "识别主体、场景与关键信息",
      status: "分析中",
      icon: "AI",
      tags: "主体识别|场景标签|OCR",
      confidence: "96%",
      progress: "96%",
      accent: "#7c3aed",
      tint: "#f1ecff",
    },
  },
  {
    id: "deliver",
    type: "image-deliver",
    position: { x: 792, y: 180 },
    data: {
      image: EXAMPLE_IMAGES.deliver,
      stage: "03 · 结果输出",
      title: "输出结果",
      detail: "生成摘要并发送给下游",
      status: "已同步",
      icon: "OUT",
      tags: "摘要|结构化|Webhook",
      confidence: "100%",
      progress: "100%",
      accent: "#0f9f7a",
      tint: "#e8f8f2",
    },
  },
];

/**
 * 运行示例；通过 FlowSDK.create() 得到的实例调用。
 * 也可以从控制台执行：FlowExample.customNode.run()
 */
export async function runCustomNodeExample(sdkInstance) {
  const sdk = sdkInstance ?? (await FlowSDK.create());
  sdk.clear();

  for (const [key, definition] of Object.entries(EXAMPLE_NODE_TYPES)) {
    sdk.defineNodeType(key, definition);
  }

  const nodeIds = [];
  for (const node of EXAMPLE_NODES) {
    nodeIds.push(
      await sdk.addNode({
        id: node.id,
        type: node.type,
        x: node.position.x,
        y: node.position.y,
        data: node.data,
      }),
    );
  }

  const edgeIds = [
    sdk.addEdge({ source: nodeIds[0], target: nodeIds[1], label: "图像数据" }),
    sdk.addEdge({ source: nodeIds[1], target: nodeIds[2], label: "识别结果" }),
  ];

  sdk.fitView();
  sdk.selectNode(nodeIds[1]);
  return { nodeIds, edgeIds };
}

// 两个后端读取同一份可移植画布，图片取自本地，避免远程资源影响对照。
export async function mediaDocument() {
  const assets = {};
  const registry = {
    registerImageAsset(id, _mime, bytes) {
      let binary = "";
      for (let i = 0; i < bytes.length; i += 8192) {
        binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
      }
      assets[id] = btoa(binary);
    },
  };
  const details = [
    "从表单接收图片，读取文件尺寸与格式。校验通过后，将原图送往分析节点。",
    "检测图像主体与场景，使用 OCR 提取中英文内容，标记需要人工复核的字段。",
    "将识别结果整理成 JSON，通过 Webhook 推送到下游，并保存任务摘要。",
  ];
  const nodes = await Promise.all(EXAMPLE_NODES.map(async ({ id, type, position, data }, i) => {
    const props = { ...data, image: "/" + id + ".png", detail: details[i] };
    if (!i) props.tags = "PNG|原始素材|本地图片";
    const size = { width: 328, height: 338 };
    const tree = await compileRenderTree(registry, MediaCard({ data: props }));
    const ports = [];
    if (i > 0) ports.push({ id: "in", direction: "input", side: "left", offset: 0.5 });
    if (i < 2) ports.push({ id: "out", direction: "output", side: "right", offset: 0.5 });
    return {
      id: i + 1, kind: EXAMPLE_NODE_TYPES[type].baseKind, title: props.title, detail: props.detail,
      position, size, ports, template: { template: type, props },
      renderSpec: { version: 2, ...size, tree },
    };
  }));
  const edges = [1, 2].map(id => ({
    id, source: id, target: id + 1, sourcePort: "out", targetPort: "in", label: null,
  }));
  return { format: "flow-studio", version: 1, viewport: { x: 0, y: 0, zoom: 1 }, nodes, edges, assets };
}

async function waitForFlowSdk() {
  const started = Date.now();
  while (!globalThis.FlowSDK && Date.now() - started < 15000) {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  if (!globalThis.FlowSDK) throw new Error("FlowSDK 入口未加载");
  return globalThis.FlowSDK.create();
}

function showExampleError(error) {
  console.error("[自定义节点示例] 启动失败", error);
  const panel = document.createElement("pre");
  panel.style.cssText =
    "position:fixed;left:16px;bottom:16px;z-index:10;max-width:70vw;margin:0;padding:10px 12px;" +
    "border:1px solid #fecaca;border-radius:8px;background:#fff7f7;color:#991b1b;" +
    "font:12px/1.5 ui-monospace,monospace;white-space:pre-wrap";
  panel.textContent = `自定义节点示例启动失败：${error.message ?? error}`;
  document.body.append(panel);
}

globalThis.FlowExample = Object.freeze({
  customNode: Object.freeze({ run: runCustomNodeExample }),
});

const example = new URLSearchParams(location.search).get("example");
if (example === "media" && !new URLSearchParams(location.search).has("renderer")) {
  Promise.all([waitForFlowSdk(), mediaDocument()]).then(([sdk, doc]) => {
    sdk.importDocument(doc);
    requestAnimationFrame(() => requestAnimationFrame(() => sdk.fitView()));
  }).catch(showExampleError);
}
if (example === "custom-node" && !new URLSearchParams(location.search).has("renderer")) {
  document.title = "Flow Studio · 自定义节点示例";
  waitForFlowSdk()
    .then((sdk) => runCustomNodeExample(sdk))
    .catch(showExampleError);
}
