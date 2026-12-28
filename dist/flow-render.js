/**
 * React Flow 风格的节点渲染层。
 *
 * 作者写一个 `render({ data })` 函数，返回 DOM 树形状的 VNode：
 *   { type: "div", props: { style: {...} }, children: [...] }
 * 浏览器只执行这个函数并把树归一化；布局、文字换行和绘制全部在 Rust。
 * VNode 的 style 使用 React CSSProperties 的 camelCase 名称。
 */

import { resolveImageAsset } from "./flow-dom.js";

const RENDER_TREE_VERSION = 2;
const RENDERED_TEMPLATE = "__dom_renderer__";
const MAX_STYLE_VALUE = 100_000;
const BOX_TAGS = new Set(["div", "span", "p", "section", "article", "header", "footer"]);
const SUPPORTED_STYLE_KEYS = new Set([
  "display",
  "flex",
  "flexDirection",
  "flexGrow",
  "flexShrink",
  "flexBasis",
  "alignItems",
  "justifyContent",
  "gap",
  "width",
  "height",
  "padding",
  "margin",
  "border",
  "borderWidth",
  "borderStyle",
  "borderColor",
  "borderRadius",
  "background",
  "backgroundColor",
  "color",
  "fontSize",
  "lineHeight",
  "textAlign",
  "whiteSpace",
  "objectFit",
  "fontWeight",
  "boxSizing",
]);
const DEFAULT_TEXT_STYLE = Object.freeze({
  color: Object.freeze({ r: 0, g: 0, b: 0, a: 1 }),
  fontSize: 14,
  lineHeight: 18.2,
  textAlign: "left",
  whiteSpace: "normal",
});
// 与 React Flow 的 nodeTypes 类似：renderer 是页面级注册表，不随单次
// FlowSDK.create() 返回的 WASM 句柄丢失；句柄始终共享同一份图数据。
const renderers = new Map();

function isObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function assertFiniteNumber(value, name) {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${name} 必须是有限数值`);
  }
  return value;
}

function parseNonNegative(value, name) {
  const number = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(number) || number < 0 || number > MAX_STYLE_VALUE) {
    throw new Error(`${name} 必须是 0 到 ${MAX_STYLE_VALUE} 之间的数值`);
  }
  return number;
}

function parsePx(value, name, { allowPercent = false, allowAuto = false } = {}) {
  if (typeof value === "number") {
    return parseNonNegative(value, name);
  }
  if (typeof value !== "string") {
    throw new Error(`${name} 必须是数字 px、百分比字符串或 auto`);
  }
  const text = value.trim();
  if (allowAuto && text === "auto") return "auto";
  const percent = /^(-?\d+(?:\.\d+)?)%$/.exec(text);
  if (percent && allowPercent) {
    return `${parseNonNegative(Number(percent[1]), name)}%`;
  }
  const pxValue = /^(-?\d+(?:\.\d+)?)px$/.exec(text);
  if (pxValue) {
    return parseNonNegative(Number(pxValue[1]), name);
  }
  if (text === "0") return 0;
  throw new Error(`${name} 只支持数字 px${allowPercent ? "、百分比" : ""}${allowAuto ? " 或 auto" : ""}`);
}

function parseLengthList(value, name) {
  if (typeof value === "number") {
    const valuePx = parseNonNegative(value, name);
    return [valuePx, valuePx, valuePx, valuePx];
  }
  if (typeof value !== "string") {
    throw new Error(`${name} 必须是数字 px 或 CSS px 简写`);
  }
  const parts = value.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0 || parts.length > 4) {
    throw new Error(`${name} 只能是 1 到 4 个 px 值（例如 "8px 4px 0"）`);
  }
  const values = parts.map((part) => {
    if (part === "0") return 0;
    const match = /^(-?\d+(?:\.\d+)?)px$/.exec(part);
    if (!match) throw new Error(`${name} 只支持 px 简写，不能使用 ${part}`);
    return parseNonNegative(Number(match[1]), name);
  });
  if (values.length === 1) return [values[0], values[0], values[0], values[0]];
  if (values.length === 2) return [values[0], values[1], values[0], values[1]];
  if (values.length === 3) return [values[0], values[1], values[2], values[1]];
  return values;
}

function parseRadius(value) {
  if (typeof value === "number") {
    const pxValue = parseNonNegative(value, "borderRadius");
    return [pxValue, pxValue, pxValue, pxValue];
  }
  if (typeof value !== "string") {
    throw new Error("borderRadius 必须是数字 px 或 1 到 4 个 px 值");
  }
  const raw = value.trim().split(/\s+/).filter(Boolean);
  if (raw.length === 0 || raw.length > 4) {
    throw new Error("borderRadius 只能是 1 到 4 个 px 值");
  }
  const values = raw.map((part) => {
    const match = /^(-?\d+(?:\.\d+)?)px$/.exec(part);
    if (!match) throw new Error(`borderRadius 只支持 px，不能使用 ${part}`);
    return parseNonNegative(Number(match[1]), "borderRadius");
  });
  if (values.length === 1) return [values[0], values[0], values[0], values[0]];
  if (values.length === 2) return [values[0], values[1], values[0], values[1]];
  if (values.length === 3) return [values[0], values[1], values[2], values[1]];
  return values;
}

function parseColor(value, name) {
  if (typeof value !== "string") {
    throw new Error(`${name} 必须是颜色字符串（#rgb/#rrggbb/#rrggbbaa/rgb()/rgba() 或 white/black/transparent）`);
  }
  let text = value.trim().toLowerCase();
  if (text === "white") text = "#ffffff";
  else if (text === "black") text = "#000000";
  else if (text === "transparent") text = "rgba(0, 0, 0, 0)";
  if (/^#[0-9a-f]+$/.test(text)) {
    const hex = text.slice(1);
    if (hex.length === 3 || hex.length === 4) {
      const values = [...hex].map((digit) => parseInt(digit + digit, 16));
      return {
        r: values[0] / 255,
        g: values[1] / 255,
        b: values[2] / 255,
        a: (values[3] ?? 255) / 255,
      };
    }
    if (hex.length === 6 || hex.length === 8) {
      const values = [0, 2, 4, 6].map((index) =>
        index + 2 <= hex.length ? parseInt(hex.slice(index, index + 2), 16) : 255,
      );
      return {
        r: values[0] / 255,
        g: values[1] / 255,
        b: values[2] / 255,
        a: values[3] / 255,
      };
    }
  }
  const rgb = /^rgba?\(([^)]+)\)$/.exec(text);
  if (rgb) {
    const parts = rgb[1].split(",").map((part) => part.trim());
    if (parts.length === 3 || parts.length === 4) {
      const channels = parts.slice(0, 3).map((part) => {
        const n = Number(part.endsWith("%") ? (Number(part.slice(0, -1)) / 100) * 255 : part);
        if (!Number.isFinite(n) || n < 0 || n > 255) return Number.NaN;
        return n;
      });
      let alpha = 1;
      if (parts.length === 4) {
        alpha = Number(parts[3].endsWith("%") ? Number(parts[3].slice(0, -1)) / 100 : parts[3]);
      }
      if (channels.every(Number.isFinite) && Number.isFinite(alpha) && alpha >= 0 && alpha <= 1) {
        return { r: channels[0] / 255, g: channels[1] / 255, b: channels[2] / 255, a: alpha };
      }
    }
  }
  throw new Error(`${name} 的颜色值 \`${value}\` 无效或不支持（只支持 sRGB 颜色）`);
}

function parseFontSize(value) {
  const size = parsePx(value, "fontSize");
  if (size < 1 || size > 512) throw new Error("fontSize 必须在 1 到 512 之间");
  return size;
}

function normalizeStyle(input, inherited) {
  if (input === undefined || input === null) input = {};
  if (!isObject(input)) throw new Error("VNode props.style 必须是对象（React CSSProperties 子集）");
  const out = {};
  const nextInherited = { ...inherited };
  const raw = input;
  for (const key of Object.keys(raw)) {
    if (!SUPPORTED_STYLE_KEYS.has(key)) {
      throw new Error(
        `VNode style 不支持属性 \`${key}\`；支持 React CSSProperties 子集：${[...SUPPORTED_STYLE_KEYS].join(", ")}`,
      );
    }
  }
  let effectiveFontSize = inherited.fontSize;
  if (raw.fontSize !== undefined && raw.fontSize !== null) {
    effectiveFontSize = parseFontSize(raw.fontSize);
  }

  // React 的 flex 简写：flex: 1 -> 1 1 0%。
  if (raw.flex !== undefined && raw.flex !== null) {
    const grow = assertFiniteNumber(raw.flex, "flex");
    if (grow < 0) throw new Error("flex 必须是非负数字");
    out.flexGrow = grow;
    out.flexShrink = 1;
    out.flexBasis = "0%";
  }
  if (raw.background !== undefined && raw.background !== null) {
    out.backgroundColor = parseColor(raw.background, "background");
  }
  if (raw.border !== undefined && raw.border !== null) {
    if (typeof raw.border !== "string") {
      throw new Error("border 只支持 \"1px solid #rrggbb\" 形式的简写");
    }
    const match = /^(\d+(?:\.\d+)?)px\s+(solid|none)\s+(.+)$/.exec(raw.border.trim());
    if (!match) throw new Error("border 只支持 \"1px solid #rrggbb\" 形式的简写");
    out.borderWidth = match[2] === "none" ? 0 : parseNonNegative(Number(match[1]), "border");
    if (match[2] === "solid") out.borderColor = parseColor(match[3], "border");
  }

  for (const [key, value] of Object.entries(raw)) {
    if (value === undefined || value === null) continue;
    switch (key) {
      case "display":
        if (!["flex", "block", "none"].includes(value)) {
          throw new Error(`display: ${value} 暂不支持（只支持 flex、block、none）`);
        }
        out.display = value;
        break;
      case "flexDirection":
        if (!["row", "column"].includes(value)) {
          throw new Error(`flexDirection: ${value} 暂不支持（只支持 row、column）`);
        }
        out.flexDirection = value;
        break;
      case "alignItems":
        if (!["flex-start", "center", "flex-end", "stretch"].includes(value)) {
          throw new Error(`alignItems: ${value} 暂不支持`);
        }
        out.alignItems = value;
        break;
      case "justifyContent":
        if (!["flex-start", "center", "flex-end", "space-between", "space-around"].includes(value)) {
          throw new Error(`justifyContent: ${value} 暂不支持`);
        }
        out.justifyContent = value;
        break;
      case "gap":
        out.gap = parsePx(value, "gap");
        break;
      case "width":
        out.width = parsePx(value, "width", { allowPercent: true, allowAuto: true });
        break;
      case "height":
        out.height = parsePx(value, "height", { allowPercent: true, allowAuto: true });
        break;
      case "flexGrow":
        out.flexGrow = parseNonNegative(value, "flexGrow");
        break;
      case "flexShrink":
        out.flexShrink = parseNonNegative(value, "flexShrink");
        break;
      case "flexBasis":
        out.flexBasis = parsePx(value, "flexBasis", { allowPercent: true, allowAuto: true });
        break;
      case "padding":
        out.padding = parseLengthList(value, "padding");
        break;
      case "margin":
        out.margin = parseLengthList(value, "margin");
        break;
      case "borderWidth":
        out.borderWidth = parsePx(value, "borderWidth");
        break;
      case "borderStyle":
        if (value !== "solid" && value !== "none") {
          throw new Error("borderStyle 只支持 solid 或 none");
        }
        if (value === "none") out.borderWidth = 0;
        break;
      case "borderColor":
        out.borderColor = parseColor(value, "borderColor");
        break;
      case "borderRadius":
        out.borderRadius = parseRadius(value);
        break;
      case "backgroundColor":
        out.backgroundColor = parseColor(value, "backgroundColor");
        break;
      case "color":
        out.color = parseColor(value, "color");
        nextInherited.color = out.color;
        break;
      case "fontSize":
        out.fontSize = effectiveFontSize;
        nextInherited.fontSize = effectiveFontSize;
        break;
      case "lineHeight": {
        let lineHeight;
        if (typeof value === "number") {
          if (!Number.isFinite(value) || value <= 0) throw new Error("lineHeight 必须是正数");
          lineHeight = value * effectiveFontSize;
        } else if (value === "normal") {
          lineHeight = effectiveFontSize * 1.3;
        } else {
          lineHeight = parsePx(value, "lineHeight");
        }
        out.lineHeight = lineHeight;
        nextInherited.lineHeight = lineHeight;
        break;
      }
      case "textAlign":
        if (!["left", "center", "right"].includes(value)) throw new Error("textAlign 只支持 left、center、right");
        out.textAlign = value;
        nextInherited.textAlign = value;
        break;
      case "whiteSpace":
        if (!["normal", "nowrap"].includes(value)) throw new Error("whiteSpace 只支持 normal、nowrap");
        out.whiteSpace = value;
        nextInherited.whiteSpace = value;
        break;
      case "objectFit":
        if (!["fill", "contain", "cover", "none", "scale-down"].includes(value)) {
          throw new Error(`objectFit: ${value} 暂不支持`);
        }
        out.objectFit = value;
        break;
      case "fontWeight":
        if (value !== 400 && value !== "400" && value !== "normal") {
          throw new Error("fontWeight 目前只支持 400（normal）");
        }
        break;
      case "boxSizing":
        if (value !== "border-box") throw new Error("boxSizing 目前只支持 border-box");
        break;
      case "flex":
      case "background":
      case "border":
        // 已在上面按简写处理。
        break;
      default:
        // 未知 key 在顶部的白名单检查里已经报错；这里只是 exhaustive 占位。
        break;
    }
  }
  if (out.borderWidth > 0 && !out.borderColor) {
    out.borderColor = { r: 0, g: 0, b: 0, a: 1 };
  }
  return { style: out, inherited: nextInherited };
}

async function normalizeElement(sdk, node, inherited) {
  if (!isObject(node) || typeof node.type !== "string") {
    throw new Error("VNode 必须是 { type, props?, children? } 对象");
  }
  const tag = node.type.toLowerCase();
  if (tag !== "img" && !BOX_TAGS.has(tag)) {
    throw new Error(`VNode 不支持标签 <${node.type}>；支持 ${[...BOX_TAGS].join("、")}、img`);
  }
  if (node.props !== undefined && !isObject(node.props)) {
    throw new Error(`VNode <${tag}> 的 props 必须是对象`);
  }
  const props = node.props ?? {};
  const allowedProps = new Set(tag === "img" ? ["style", "src", "alt", "children"] : ["style", "children"]);
  for (const key of Object.keys(props)) {
    if (!allowedProps.has(key)) {
      throw new Error(`VNode <${tag}> 不支持属性 \`${key}\`；可用属性：${[...allowedProps].join(", ")}`);
    }
  }
  const normalizedStyle = normalizeStyle(props.style, inherited);
  if (tag === "img") {
    if (props.children !== undefined) throw new Error("VNode <img> 不能有 children");
    if (typeof props.src !== "string" || props.src.trim().length === 0) {
      throw new Error("VNode <img> 需要非空的 props.src");
    }
    const assetId = await resolveImageAsset(sdk, props.src);
    return { kind: "image", assetId, style: normalizedStyle.style };
  }
  const rawChildren = node.children !== undefined ? node.children : props.children;
  const children = await normalizeChildrenWithElements(sdk, rawChildren, normalizedStyle.inherited);
  return { kind: "box", style: normalizedStyle.style, children };
}

async function normalizeChildrenWithElements(sdk, value, inherited) {
  if (value === undefined || value === null || value === false || value === true) return [];
  if (Array.isArray(value)) {
    const result = [];
    for (const child of value) {
      result.push(...(await normalizeChildrenWithElements(sdk, child, inherited)));
    }
    return result;
  }
  if (typeof value === "string" || typeof value === "number") {
    const text = String(value);
    return text.length === 0 ? [] : [{ kind: "text", text, style: { ...inherited } }];
  }
  if (isObject(value)) return [await normalizeElement(sdk, value, inherited)];
  throw new Error("VNode children 只支持字符串、数字、VNode 或它们的数组");
}

export async function compileRenderTree(sdk, rendered) {
  if (Array.isArray(rendered)) {
    const children = await normalizeChildrenWithElements(sdk, rendered, DEFAULT_TEXT_STYLE);
    return {
      kind: "box",
      style: {
        display: "flex",
        flexDirection: "column",
        width: "100%",
        height: "100%",
      },
      children,
    };
  }
  if (!isObject(rendered)) {
    throw new Error("render({ data }) 必须返回一个 VNode（或 VNode 数组）");
  }
  return normalizeElement(sdk, rendered, DEFAULT_TEXT_STYLE);
}

function contextData(input) {
  if (input.data !== undefined && !isObject(input.data)) throw new Error("节点 data 必须是对象");
  if (input.props !== undefined && !isObject(input.props)) throw new Error("节点 props 必须是对象");
  const data = { ...(input.props ?? {}), ...(input.data ?? {}) };
  for (const [key, value] of Object.entries(data)) {
    if (typeof value !== "string") {
      throw new Error(`节点 data.${key} 目前必须是字符串（RenderTree v2 的 props 仍是字符串表）`);
    }
  }
  return data;
}

function positiveSize(value, name) {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) {
    throw new Error(`${name} 必须是有限正数`);
  }
  return value;
}

function nodeTextProps(data, typeDefinition, input, previous) {
  const title = input.title ?? data.title ?? previous?.title ?? typeDefinition?.defaultTitle ?? "";
  const detail = input.detail ?? data.detail ?? previous?.detail ?? typeDefinition?.defaultDetail ?? "";
  return { title: String(title), detail: String(detail) };
}

async function compileNode(sdk, renderer, context) {
  let rendered;
  try {
    rendered = await renderer(context);
  } catch (error) {
    throw new Error(`节点类型 \`${context.type}\` 的 render({ data }) 执行失败：${error.message ?? error}`);
  }
  const tree = await compileRenderTree(sdk, rendered);
  return { version: RENDER_TREE_VERSION, width: context.width, height: context.height, tree };
}

async function addRenderedNode(sdk, rawAdd, input, renderer) {
  const typeDefinition = sdk.getNodeType(input.type);
  if (!typeDefinition) throw new Error(`未定义节点类型 \`${input.type}\`，请先调用 defineNodeType`);
  const data = contextData(input);
  const width = positiveSize(input.width ?? typeDefinition.width, "width");
  const height = positiveSize(input.height ?? typeDefinition.height, "height");
  const { title, detail } = nodeTextProps(data, typeDefinition, input);
  const context = { id: input.id, type: input.type, data, width, height };
  const renderSpec = await compileNode(sdk, renderer, context);
  return rawAdd({
    id: input.id,
    ports: input.ports,
    type: input.type,
    title,
    detail,
    x: input.x,
    y: input.y,
    width,
    height,
    props: data,
    renderSpec,
  });
}

async function updateRenderedNode(sdk, rawUpdate, id, node, patch, renderer) {
  if (patch === undefined) patch = {};
  if (!isObject(patch)) throw new Error("updateNode 需要更新对象");
  // renderer 的输入不含位置，移动时复用现有的渲染树和 Rust 布局。
  if (Object.keys(patch).every((key) => ["x", "y", "ports"].includes(key))) {
    return rawUpdate(id, patch);
  }
  const { data: dataPatch, props: propsPatch, ...rawPatch } = patch;
  if (dataPatch !== undefined && !isObject(dataPatch)) throw new Error("updateNode data 必须是对象");
  if (propsPatch !== undefined && !isObject(propsPatch)) throw new Error("updateNode props 必须是对象");
  const data = { ...(node.props ?? {}), ...(propsPatch ?? {}), ...(dataPatch ?? {}) };
  for (const [key, value] of Object.entries(data)) {
    if (typeof value !== "string") throw new Error(`节点 data.${key} 目前必须是字符串`);
  }
  const width = positiveSize(patch.width ?? node.width, "width");
  const height = positiveSize(patch.height ?? node.height, "height");
  const typeDefinition = sdk.getNodeType(node.type);
  const { title, detail } = nodeTextProps(data, typeDefinition, patch, node);
  const context = { id: node.id, type: node.type, data, width, height };
  const renderSpec = await compileNode(sdk, renderer, context);
  return rawUpdate(id, {
    ...rawPatch,
    title,
    detail,
    width,
    height,
    props: data,
    renderSpec,
  });
}

/**
 * 给 WASM SDK 实例叠加 React Flow 风格的节点 renderer 支持。
 * 原有的 HTML 模板 API 保留，互不干扰。
 */
export function attachNodeRenderers(sdk) {
  if (sdk && sdk.__flowNodeRenderersState) return sdk;
  const rawDefine = sdk.defineNodeType.bind(sdk);
  const rawAdd = sdk.addNode.bind(sdk);
  const rawUpdate = sdk.updateNode.bind(sdk);
  const state = { rawDefine, rawAdd, rawUpdate };
  Object.defineProperty(sdk, "__flowNodeRenderersState", {
    configurable: true,
    value: state,
  });

  Object.defineProperties(sdk, {
    defineNodeType: {
      configurable: true,
      writable: true,
      value(key, definition) {
        if (!isObject(definition)) return rawDefine(key, definition);
        if (definition.render !== undefined && typeof definition.render !== "function") {
          throw new Error(`节点类型 \`${key}\` 的 render 必须是函数 (context) => VNode`);
        }
        if (typeof definition.render === "function") {
          const { render, ...rest } = definition;
          const result = rawDefine(key, { ...rest, template: RENDERED_TEMPLATE });
          renderers.set(key, render);
          return result;
        }
        // 旧节点和撤销后的类型仍需使用已注册的 renderer。
        return rawDefine(key, definition);
      },
    },
    addNode: {
      configurable: true,
      writable: true,
      value(input) {
        const renderer =
          input && typeof input.type === "string" ? renderers.get(input.type) : undefined;
        if (renderer && sdk.getNodeType(input.type)?.template === RENDERED_TEMPLATE) return addRenderedNode(sdk, rawAdd, input, renderer);
        return rawAdd(input);
      },
    },
    updateNode: {
      configurable: true,
      writable: true,
      value(id, patch) {
        const node = renderers.size ? sdk.getNode(id) : null;
        const renderer = node ? renderers.get(node.type) : undefined;
        if (renderer && node.template === RENDERED_TEMPLATE) return updateRenderedNode(sdk, rawUpdate, id, node, patch, renderer);
        if (patch?.data !== undefined) throw new Error("更新 data 前请先注册该节点的 render 函数");
        return rawUpdate(id, patch);
      },
    },
  });
  return sdk;
}
