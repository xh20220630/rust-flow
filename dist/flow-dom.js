/**
 * Flow Studio 的 DOM 节点模板转换层。
 *
 * 调用方用普通 <template> 和 CSS 写节点外观。这里在浏览器里完成样式求值、
 * 布局、换行和资源等待，然后把结果转换成 NodeRenderSpec。Rust 画布只接收
 * 这份有限图元，不解析 HTML/CSS，也不运行模板里的脚本。
 *
 * v1 的边界见 docs/custom-node-templates.md。转换器会拒绝白名单之外的标签、
 * 属性或计算样式，不做静默降级。
 */

const FONT_FAMILY = "IBM Plex Sans";
const CJK_FONT_FAMILY = "Noto Sans SC";
const FONT_WEIGHT = 400;
const FONT_URL = new URL("IBMPlexSans-Regular.ttf", import.meta.url).href;
const CJK_FONT_URL = new URL("NotoSansSC-Regular.ttf", import.meta.url).href;

const ALLOWED_TAGS = new Set(["DIV", "SPAN", "P", "IMG", "BR"]);
const ALLOWED_ATTRIBUTES = new Set([
  "class",
  "id",
  "style",
  "data-flow-bind",
  "src",
  "alt",
  "width",
  "height",
]);
const PROP_NAME = /^[A-Za-z_][A-Za-z0-9_-]*$/;
const ALLOWED_DISPLAY = new Set(["block", "flex", "inline", "inline-block", "none"]);
const ALLOWED_OBJECT_FIT = new Set(["fill", "contain", "cover", "none", "scale-down"]);
const DIRECT_IMAGE_MIME = new Set([
  "image/png",
  "image/jpeg",
  "image/jpg",
  "image/webp",
  "image/gif",
  "image/bmp",
  "image/x-ms-bmp",
  "image/tiff",
  "image/x-tiff",
  "image/x-icon",
  "image/vnd.microsoft.icon",
  "image/ico",
  "image/x-portable-bitmap",
  "image/x-portable-graymap",
  "image/x-portable-pixmap",
  "image/x-portable-anymap",
]);
const MAX_RASTER_PIXELS = 64 * 1024 * 1024;
const MAX_RASTER_SIDE = 16384;

let measurementFontPromise;

/** Node 文档里保存的模板实例 props；模板本体不进入文档。 */
const templates = new Map();

export function attachFlowTemplates(sdk) {
  if (typeof sdk.defineNodeTemplate === "function") return sdk;

  Object.defineProperties(sdk, {
    defineNodeTemplate: {
      configurable: true,
      value: (key, options) => defineNodeTemplate(key, options),
    },
    addTemplateNode: {
      configurable: true,
      value: (input) => addTemplateNode(sdk, input),
    },
    updateTemplateNode: {
      configurable: true,
      value: (id, patch) => updateTemplateNode(sdk, id, patch),
    },
  });
  return sdk;
}

async function defineNodeTemplate(key, options = {}) {
  if (typeof key !== "string" || !PROP_NAME.test(key)) {
    throw new Error(`模板名称 \`${key}\` 无效：只能包含 ASCII 字母、数字、下划线和连字符`);
  }
  if (
    options === null ||
    typeof options !== "object" ||
    Array.isArray(options) ||
    options.source === undefined
  ) {
    throw new Error("defineNodeTemplate 需要 { source, props? }，source 是 <template>、HTML 字符串或 DocumentFragment");
  }

  const content = cloneTemplateSource(options.source);
  const styles = extractStyles(content);
  validateStaticTemplate(content);
  const bindings = inspectBindings(content);
  const props = normalizePropsSchema(options.props, bindings);
  const template = { key, content, styles, props };
  templates.set(key, template);
  return key;
}

async function addTemplateNode(sdk, input = {}) {
  if (input === null || typeof input !== "object" || Array.isArray(input)) {
    throw new Error("addTemplateNode 需要对象参数");
  }
  if (typeof input.type !== "string" || input.type.length === 0) {
    throw new Error("addTemplateNode 需要节点类型 `type`");
  }

  const type = sdk.getNodeType(input.type);
  if (!type) throw new Error(`未定义节点类型 \`${input.type}\`，请先调用 defineNodeType`);
  if (!type.template) {
    throw new Error(`节点类型 \`${input.type}\` 没有关联模板；请用 defineNodeType({ template }) 注册`);
  }
  const template = requireTemplate(type.template);
  const width = input.width ?? type.width;
  const height = input.height ?? type.height;
  assertPositiveSize(width, height);

  const props = resolveProps(template, input.props);
  // `title` / `detail` remain the document's legacy labels. When the template
  // declares them as props, an explicit input override must also drive the
  // rendered content instead of only changing the label.
  if (input.title !== undefined && template.props.has("title")) props.title = input.title;
  if (input.detail !== undefined && template.props.has("detail")) props.detail = input.detail;
  const renderSpec = await compileTemplate(template, { width, height, props, sdk });
  const title = input.title ?? (typeof props.title === "string" ? props.title : type.defaultTitle ?? "");
  const detail = input.detail ?? (typeof props.detail === "string" ? props.detail : type.defaultDetail ?? "");

  return sdk.addNode({
    id: input.id,
    ports: input.ports,
    type: input.type,
    title,
    detail,
    x: input.x,
    y: input.y,
    width,
    height,
    props,
    renderSpec,
  });
}

async function updateTemplateNode(sdk, id, patch = {}) {
  if (patch === null || typeof patch !== "object" || Array.isArray(patch)) {
    throw new Error("updateTemplateNode 需要一个更新对象");
  }
  const allowed = new Set(["title", "detail", "props", "width", "height", "x", "y", "ports"]);
  for (const key of Object.keys(patch)) {
    if (!allowed.has(key)) {
      throw new Error(`updateTemplateNode 不支持字段 \`${key}\`；可更新 title、detail、props、width、height、x、y、ports`);
    }
  }

  const node = sdk.getNode(id);
  if (!node) return false;
  if (!node.template) throw new Error(`节点 \`${node.id}\` 不是模板节点`);

  const changesPlacement = patch.x !== undefined || patch.y !== undefined || patch.ports !== undefined;
  const changesRender =
    patch.props !== undefined ||
    patch.title !== undefined ||
    patch.detail !== undefined ||
    patch.width !== undefined ||
    patch.height !== undefined;

  if (changesPlacement && !changesRender) {
    return sdk.updateNode(id, { x: patch.x, y: patch.y, ports: patch.ports });
  }

  const template = requireTemplate(node.template);
  const propsPatch = { ...(patch.props ?? {}) };
  if (patch.title !== undefined && template.props.has("title")) propsPatch.title = patch.title;
  if (patch.detail !== undefined && template.props.has("detail")) propsPatch.detail = patch.detail;
  const nextProps = resolveProps(template, { ...(node.props ?? {}), ...propsPatch });
  const width = patch.width ?? node.width;
  const height = patch.height ?? node.height;
  assertPositiveSize(width, height);
  const renderSpec = await compileTemplate(template, { width, height, props: nextProps, sdk });

  return sdk.updateNode(id, {
    // The legacy title/detail fields drive diagnostics and the existing
    // Inspector. When a template declares matching props, keep them in sync
    // unless the caller explicitly overrides them.
    title: patch.title ?? (typeof nextProps.title === "string" ? nextProps.title : node.title),
    detail: patch.detail ?? (typeof nextProps.detail === "string" ? nextProps.detail : node.detail),
    props: nextProps,
    renderSpec,
    width,
    height,
    ports: patch.ports,
    x: patch.x,
    y: patch.y,
  });
}

function requireTemplate(key) {
  const template = templates.get(key);
  if (!template) {
    throw new Error(`找不到模板 \`${key}\`：请在当前页面先调用 sdk.defineNodeTemplate(key, ...)`);
  }
  return template;
}

function cloneTemplateSource(source) {
  const content = document.createElement("template").content;
  if (typeof source === "string") {
    const parsed = document.createElement("template");
    parsed.innerHTML = source;
    content.append(document.importNode(parsed.content, true));
  } else if (source instanceof DocumentFragment) {
    content.append(document.importNode(source, true));
  } else if (source instanceof HTMLTemplateElement) {
    content.append(document.importNode(source.content, true));
  } else if (source instanceof Element) {
    content.append(document.importNode(source, true));
  } else {
    throw new Error("模板 source 必须是 <template>、HTML 字符串、Element 或 DocumentFragment");
  }
  return content;
}

function extractStyles(content) {
  const styleElements = [...content.querySelectorAll("style")];
  let css = "";
  for (const style of styleElements) {
    css += `${style.textContent}\n`;
    style.remove();
  }
  if (/@/m.test(css)) {
    throw new Error("v1 模板样式不支持 @ 规则（如 @import、@font-face、@media、@keyframes）");
  }
  if (/\burl\s*\(/i.test(css)) {
    throw new Error("v1 模板样式不支持 url()；图片请使用带 src 属性的 <img>");
  }
  if (/:{1,2}(before|after|first-line|first-letter|marker|selection|placeholder)\b/i.test(css)) {
    throw new Error("v1 模板样式不支持伪元素");
  }
  if (/:(hover|active|focus|focus-visible|focus-within|visited|target)\b/i.test(css)) {
    throw new Error("v1 模板样式不支持交互伪类（hover、focus、active 等）；模板是静态外观");
  }
  return css;
}

function validateStaticTemplate(content) {
  for (const element of content.querySelectorAll("*")) {
    const tag = element.tagName;
    if (!ALLOWED_TAGS.has(tag)) {
      throw new Error(`不支持的模板标签 <${tag.toLowerCase()}>（${describeElement(element)}）；v1 只允许 div、span、p、img、br`);
    }
    for (const attribute of [...element.attributes]) {
      if (!ALLOWED_ATTRIBUTES.has(attribute.name)) {
        throw new Error(`不支持的模板属性 \`${attribute.name}\`（${describeElement(element)}）`);
      }
      if (attribute.name.startsWith("on")) {
        throw new Error(`v1 模板不能挂事件处理器（${describeElement(element)}）`);
      }
      if (attribute.name === "style" && /\burl\s*\(|@import/i.test(attribute.value)) {
        throw new Error(`v1 模板样式的 style 属性不支持 url() 或 @import（${describeElement(element)}）`);
      }
    }
    if (element.hasAttribute("src") && tag !== "IMG") {
      throw new Error(`只有 <img> 可以带 src（${describeElement(element)}）`);
    }
    if (tag === "IMG") {
      if (element.children.length > 0) {
        throw new Error(`<img> 不能包含子元素（${describeElement(element)}）`);
      }
      const src = element.getAttribute("src");
      if (!src || !src.trim()) {
        throw new Error(`<img> 必须提供非空的 src 属性（${describeElement(element)}）`);
      }
    }
    if (element.hasAttribute("data-flow-bind")) {
      if (tag === "IMG" || tag === "BR") {
        throw new Error(`data-flow-bind 只能用于文本元素，不能用于 <${tag.toLowerCase()}>`);
      }
      if (element.children.length > 0) {
        throw new Error(`data-flow-bind 元素必须是纯文本容器（${describeElement(element)}）`);
      }
      const name = element.getAttribute("data-flow-bind");
      if (!name || !PROP_NAME.test(name)) {
        throw new Error(`data-flow-bind 的 prop 名称 \`${name}\` 无效（${describeElement(element)}）`);
      }
    }
  }
}

function inspectBindings(content) {
  const bindings = [];
  for (const element of content.querySelectorAll("[data-flow-bind]")) {
    const name = element.getAttribute("data-flow-bind");
    const initial = (element.textContent ?? "").trim();
    const existing = bindings.find((binding) => binding.name === name);
    if (existing) {
      if (existing.initial !== initial) {
        throw new Error(`同一个 prop \`${name}\` 在模板里有不一致的默认文本，请在 props 中显式提供 default`);
      }
    } else {
      bindings.push({ name, initial });
    }
  }
  return bindings;
}

function normalizePropsSchema(input, bindings) {
  const bindingByName = new Map(bindings.map((binding) => [binding.name, binding]));
  const schema = new Map();

  if (input !== undefined) {
    if (input === null || typeof input !== "object" || Array.isArray(input)) {
      throw new Error("模板 props 必须是 { name: { type, default? } } 形式的对象");
    }
    for (const [name, raw] of Object.entries(input)) {
      if (!PROP_NAME.test(name)) throw new Error(`模板 prop 名称 \`${name}\` 无效`);
      if (raw === null || typeof raw !== "object" || Array.isArray(raw)) {
        throw new Error(`模板 prop \`${name}\` 必须声明为 { type: "string", default? }`);
      }
      const type = raw.type ?? "string";
      if (type !== "string") {
        throw new Error(`模板 prop \`${name}\` 的类型 \`${type}\` 不受支持；v1 只支持 string`);
      }
      if ("default" in raw && typeof raw.default !== "string") {
        throw new Error(`模板 prop \`${name}\` 的 default 必须是字符串`);
      }
      const fallback = bindingByName.get(name)?.initial ?? "";
      schema.set(name, {
        type: "string",
        default: Object.prototype.hasOwnProperty.call(raw, "default") ? raw.default : fallback,
      });
    }
  }

  for (const binding of bindings) {
    if (schema.has(binding.name)) continue;
    if (input !== undefined) {
      throw new Error(`模板使用了 data-flow-bind="${binding.name}"，但没有在 props 中声明它`);
    }
    schema.set(binding.name, { type: "string", default: binding.initial });
  }
  return schema;
}

function resolveProps(template, provided) {
  if (provided !== undefined && (provided === null || typeof provided !== "object" || Array.isArray(provided))) {
    throw new Error("props 必须是普通对象，值只能是字符串");
  }
  for (const name of Object.keys(provided ?? {})) {
    if (!template.props.has(name)) {
      throw new Error(`模板 \`${template.key}\` 没有声明 prop \`${name}\``);
    }
  }
  const resolved = {};
  for (const [name, definition] of template.props) {
    const value = provided && Object.prototype.hasOwnProperty.call(provided, name) ? provided[name] : definition.default;
    if (typeof value !== "string") {
      throw new Error(`模板 prop \`${name}\` 的值必须是字符串`);
    }
    resolved[name] = value;
  }
  return resolved;
}

function assertPositiveSize(width, height) {
  for (const [name, value] of [["width", width], ["height", height]]) {
    if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) {
      throw new Error(`模板节点 ${name} 必须是有限正数`);
    }
  }
}

function ensureMeasurementFont() {
  if (!measurementFontPromise) {
    measurementFontPromise = (async () => {
      if (typeof FontFace === "function" && document.fonts) {
        const faces = [
          [FONT_FAMILY, FONT_URL],
          [CJK_FONT_FAMILY, CJK_FONT_URL],
          ["Noto Sans Arabic", new URL("NotoSansArabic.ttf", import.meta.url).href],
          ["Noto Sans Hebrew", new URL("NotoSansHebrew.ttf", import.meta.url).href],
        ].map(
          ([family, url]) =>
            new FontFace(family, `url(${JSON.stringify(url)})`, {
              weight: String(FONT_WEIGHT),
              style: "normal",
            }),
        );
        const loaded = await Promise.all(faces.map((face) => face.load()));
        for (const face of loaded) document.fonts.add(face);
        await Promise.all([
          document.fonts.load(`${FONT_WEIGHT} 16px "${FONT_FAMILY}"`),
          document.fonts.load(`${FONT_WEIGHT} 16px "${CJK_FONT_FAMILY}"`, "中文"),
        ]);
      }
    })().catch((error) => {
      measurementFontPromise = undefined;
      throw new Error(`无法加载模板测量字体 ${FONT_FAMILY} / ${CJK_FONT_FAMILY}：${error.message ?? error}`);
    });
  }
  return measurementFontPromise;
}

const BASE_CSS = `
:host {
  all: initial;
  position: fixed !important;
  left: -100000px !important;
  top: 0 !important;
  width: 0 !important;
  height: 0 !important;
  overflow: visible !important;
  visibility: hidden !important;
  pointer-events: none !important;
  z-index: -1 !important;
}
.flow-template-root {
  position: relative;
  visibility: visible;
  box-sizing: border-box;
  margin: 0;
  padding: 0;
  font-family: "${FONT_FAMILY}", "${CJK_FONT_FAMILY}", "Noto Sans Arabic", "Noto Sans Hebrew";
  font-size: 14px;
  font-weight: ${FONT_WEIGHT};
  font-style: normal;
  line-height: normal;
  color: #1a1d29;
  text-align: left;
  white-space: normal;
  direction: ltr;
  overflow: visible;
}
.flow-template-root, .flow-template-root * {
  box-sizing: border-box;
}
.flow-template-root p {
  margin: 0;
  padding: 0;
  color: inherit;
  font: inherit;
}
.flow-template-root br {
  display: inline;
}
`;

/**
 * Shared reset for the hidden measurement host and any in-page DOM preview.
 * Exported so previews use the exact same baseline as template conversion.
 */
export const FLOW_TEMPLATE_BASE_CSS = BASE_CSS;

async function compileTemplate(template, { width, height, props, sdk }) {
  await ensureMeasurementFont();
  const content = document.importNode(template.content, true);
  const bindings = [...content.querySelectorAll("[data-flow-bind]")];
  for (const element of bindings) {
    const name = element.getAttribute("data-flow-bind");
    element.textContent = props[name];
  }

  const host = document.createElement("div");
  host.dataset.flowMeasureHost = "";
  const shadow = host.attachShadow({ mode: "open" });
  const baseStyle = document.createElement("style");
  baseStyle.textContent = BASE_CSS;
  const authorStyle = document.createElement("style");
  authorStyle.textContent = template.styles;
  const container = document.createElement("div");
  container.className = "flow-template-root";
  container.style.setProperty("width", `${width}px`, "important");
  container.style.setProperty("height", `${height}px`, "important");
  shadow.append(baseStyle, authorStyle, container);
  container.append(content);
  document.body.append(host);

  try {
    await document.fonts.ready;
    const imageAssets = await loadImageAssets(container, sdk);
    validateTemplateStyles(container);
    normalizeTemplateWhitespace(container);

    const rootRect = container.getBoundingClientRect();
    const ops = [];
    for (const child of container.childNodes) {
      collectNode(child, rootRect, ops, imageAssets);
    }
    return { version: 1, width, height, ops };
  } finally {
    host.remove();
  }
}

/**
 * 按 `<img>` 在浏览器里真正解析出来的 currentSrc 读取资源。
 *
 * 地址解析（相对路径、协议相对、HTTP(S)）、blob/data URL 都由浏览器完成；
 * 跨域地址的响应若不满足 CORS，网页脚本无法读取像素，这是浏览器的安全
 * 边界，不能靠把同一个 URL 交给 Rust 绕过。
 */
async function loadImageAssets(container, sdk) {
  const imageAssets = new Map();
  for (const image of [...container.querySelectorAll("img")]) {
    imageAssets.set(image, await registerImageElement(sdk, image));
  }
  return imageAssets;
}

/**
 * VNode 渲染树的 `<img src>` 入口（供 flow-render.js 使用）：由浏览器读取
 * 与解码，再登记成内容寻址图片资源，Rust 只看到 assetId。
 */
export async function resolveImageAsset(sdk, src) {
  if (typeof src !== "string" || src.trim().length === 0) {
    throw new Error("VNode <img> 必须提供非空的 src");
  }
  const image = new Image();
  image.decoding = "async";
  // 跨域图片走 CORS；Picsum 等服务会返回 Access-Control-Allow-Origin: *。
  // 这样既可用 image.decode() 校验，又能让后续 fetch 读到同一份字节。
  if (/^https?:\/\//i.test(src) && !src.startsWith(location.origin)) {
    image.crossOrigin = "anonymous";
  }
  image.src = src;
  return registerImageElement(sdk, image);
}

async function registerImageElement(sdk, image) {
  const raw = image.getAttribute("src") || image.src || "";
  const resolved = image.currentSrc || image.src;
  try {
    await image.decode();
  } catch (error) {
    throw new Error(`图片无法解码 ${shortUrl(resolved || raw)}：${error.message ?? error}`);
  }
  if (!image.complete || !resolved) {
    throw new Error(`图片的 src 无法解析为可加载图片：${shortUrl(raw) || "(空)"}`);
  }

  let resource;
  try {
    resource = await fetchImageBytes(resolved);
  } catch (error) {
    throw new Error(
      `无法读取图片资源 ${shortUrl(resolved)}：${error.message ?? error}。` +
        "相对地址、HTTP(S)、blob 和 data URL 都会在浏览器侧解析；跨域地址需要服务器允许 CORS。",
    );
  }

  const sniffed = sniffImageMime(resource.bytes);
  let { bytes, mime } = resource;
  if (sniffed && DIRECT_IMAGE_MIME.has(sniffed)) {
    mime = sniffed;
  } else {
    // SVG、AVIF 等 GPUI 图片解码器不直接支持的格式，交给已经加载成功的
    // 浏览器图片渲染管线转成 PNG；这样仍然只由浏览器接触原始地址。
    const normalized = normalizeImageMime(mime) || sniffed || "application/octet-stream";
    ({ bytes, mime } = await rasterizeImageToPng(image, bytes, normalized));
  }

  const assetId = await imageAssetId(bytes);
  try {
    sdk.registerImageAsset(assetId, mime, bytes);
  } catch (error) {
    throw new Error(`无法登记图片资源 ${shortUrl(resolved)}：${error.message ?? error}`);
  }
  return assetId;
}

async function fetchImageBytes(url) {
  let firstError;
  for (const credentials of ["same-origin", "include"]) {
    try {
      const response = await fetch(url, { credentials, cache: "force-cache" });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const blob = await response.blob();
      const bytes = new Uint8Array(await blob.arrayBuffer());
      if (bytes.length === 0) throw new Error("图片响应为空");
      const mime = normalizeImageMime(blob.type || response.headers.get("content-type") || "");
      return { bytes, mime };
    } catch (error) {
      if (firstError === undefined) firstError = error;
    }
  }
  throw firstError ?? new Error("图片资源不可读取");
}

/**
 * 浏览器可解码但 GPUI 的 `ImageFormat` 不接受时，把已经成功加载的图片转成 PNG。
 * 读取字节来自 `fetch`，因此不依赖 `<img>` 元素的 canvas 源清洁状态。
 */
async function rasterizeImageToPng(image, bytes, mime) {
  const blobUrl = URL.createObjectURL(new Blob([bytes], { type: mime || "application/octet-stream" }));
  const raster = new Image();
  try {
    raster.src = blobUrl;
    try {
      await raster.decode();
    } catch (error) {
      throw new Error(`图片格式不受 GPUI 支持，且浏览器无法将其转换为 PNG：${error.message ?? error}`);
    }
    const rect = image.getBoundingClientRect();
    const width = raster.naturalWidth || Math.ceil(rect.width * Math.max(1, devicePixelRatio));
    const height = raster.naturalHeight || Math.ceil(rect.height * Math.max(1, devicePixelRatio));
    if (!(width > 0 && height > 0)) {
      throw new Error("图片没有可用的固有尺寸，无法转换为 PNG");
    }
    if (width > MAX_RASTER_SIDE || height > MAX_RASTER_SIDE || width * height > MAX_RASTER_PIXELS) {
      throw new Error(`图片尺寸 ${width}×${height} 过大，无法转换为受支持的 PNG 资源`);
    }
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("浏览器无法创建图片转换用的 2D 上下文");
    context.drawImage(raster, 0, 0, width, height);
    const png = await new Promise((resolve, reject) => {
      canvas.toBlob(
        (blob) => (blob ? resolve(blob) : reject(new Error("canvas.toBlob 没有生成 PNG"))),
        "image/png",
      );
    });
    return { bytes: new Uint8Array(await png.arrayBuffer()), mime: "image/png" };
  } finally {
    URL.revokeObjectURL(blobUrl);
  }
}

async function imageAssetId(bytes) {
  if (globalThis.crypto?.subtle) {
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    const hex = [...new Uint8Array(digest)].map((value) => value.toString(16).padStart(2, "0")).join("");
    return `img-${hex}`;
  }
  // Only needed outside secure contexts (localhost/HTTPS have SubtleCrypto).
  let hash = 0x811c9dc5;
  for (const value of bytes) {
    hash ^= value;
    hash = Math.imul(hash, 0x01000193);
  }
  return `img-fnv-${bytes.length.toString(16)}-${(hash >>> 0).toString(16)}`;
}

function normalizeImageMime(value) {
  return String(value || "").split(";")[0].trim().toLowerCase();
}

function shortUrl(value) {
  const text = String(value || "");
  if (text.startsWith("data:")) return `${text.slice(0, 48)}…`;
  return text.length > 96 ? `${text.slice(0, 93)}…` : text;
}

function sniffImageMime(bytes) {
  const starts = (signature) =>
    bytes.length >= signature.length && signature.every((value, index) => bytes[index] === value);
  if (starts([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return "image/png";
  if (starts([0xff, 0xd8, 0xff])) return "image/jpeg";
  if (starts([0x47, 0x49, 0x46, 0x38, 0x37, 0x61]) || starts([0x47, 0x49, 0x46, 0x38, 0x39, 0x61])) {
    return "image/gif";
  }
  if (
    bytes.length >= 12 &&
    starts([0x52, 0x49, 0x46, 0x46]) &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50
  ) {
    return "image/webp";
  }
  if (starts([0x42, 0x4d])) return "image/bmp";
  if (starts([0x49, 0x49, 42, 0]) || starts([0x4d, 0x4d, 0, 42])) return "image/tiff";
  if (starts([0, 0, 1, 0])) return "image/x-icon";
  if (bytes.length >= 2 && bytes[0] === 0x50 && bytes[1] >= 0x31 && bytes[1] <= 0x36) {
    return "image/x-portable-anymap";
  }
  const prefix = new TextDecoder("utf-8")
    .decode(bytes.subarray(0, Math.min(bytes.length, 1024)))
    .replace(/^\uFEFF/, "")
    .trimStart();
  if (prefix.startsWith("<svg") || (prefix.startsWith("<?xml") && prefix.includes("<svg"))) {
    return "image/svg+xml";
  }
  return null;
}

function validateTemplateStyles(container) {
  for (const element of container.querySelectorAll("*")) {
    const style = getComputedStyle(element);
    validateElementStyle(element, style, container);
  }
}

function validateElementStyle(element, style, container) {
  const tag = element.tagName;
  const at = `模板元素 ${describeElement(element)}`;
  const display = style.display;

  if (!ALLOWED_DISPLAY.has(display)) {
    throw unsupported(at, "display", display);
  }
  if (display === "none") return;

  // v1 is deliberately static and does not have a layer/blending implementation.
  assertEqual(at, "position", style.position, "static");
  assertEqual(at, "float", style.float, "none");
  assertEqual(at, "clear", style.clear, "none");
  assertEqual(at, "transform", style.transform, "none");
  assertEqual(at, "translate", style.translate || "none", "none");
  assertEqual(at, "rotate", style.rotate || "none", "none");
  assertEqual(at, "scale", style.scale || "none", "none");
  assertEqual(at, "filter", style.filter, "none");
  assertEqual(at, "backdropFilter", style.backdropFilter || "none", "none");
  assertEqual(at, "clipPath", style.clipPath || "none", "none");
  assertEqual(at, "boxShadow", style.boxShadow, "none");
  assertEqual(at, "textShadow", style.textShadow, "none");
  assertEqual(at, "mixBlendMode", style.mixBlendMode, "normal");
  assertEqual(at, "opacity", style.opacity, "1");
  assertEqual(at, "zIndex", style.zIndex, "auto");
  assertEqual(at, "direction", style.direction, "ltr");
  assertEqual(at, "writingMode", style.writingMode, "horizontal-tb");
  assertEqual(at, "visibility", style.visibility, "visible");
  assertEqual(at, "order", style.order, "0");
  assertEqual(at, "animationName", style.animationName, "none");
  assertEqual(at, "transitionDuration", style.transitionDuration, "0s");
  assertEqual(at, "outlineStyle", style.outlineStyle, "none");
  assertEqual(at, "backgroundImage", style.backgroundImage, "none");
  assertEqual(at, "borderImageSource", style.borderImageSource, "none");
  assertEqual(at, "textOverflow", style.textOverflow, "clip");
  assertEqual(at, "fontStyle", style.fontStyle, "normal");
  assertEqual(at, "fontWeight", style.fontWeight, String(FONT_WEIGHT));
  assertEqual(at, "fontStretch", style.fontStretch || "100%", "100%");
  assertEqual(at, "textDecorationLine", style.textDecorationLine, "none");
  assertEqual(at, "textTransform", style.textTransform, "none");
  assertEqual(at, "fontFeatureSettings", style.fontFeatureSettings || "normal", "normal");
  assertEqual(at, "fontVariant", style.fontVariant || "normal", "normal");
  assertEqual(at, "columnCount", style.columnCount || "auto", "auto");
  if (!["normal", "nowrap"].includes(style.whiteSpace)) {
    throw unsupported(at, "white-space", style.whiteSpace);
  }
  if (!["normal", "0px"].includes(style.letterSpacing)) {
    throw unsupported(at, "letter-spacing", style.letterSpacing);
  }
  if (!["normal", "0px"].includes(style.wordSpacing)) {
    throw unsupported(at, "word-spacing", style.wordSpacing);
  }
  if (!isOnlyFontFamily(style.fontFamily)) {
    throw unsupported(at, "font-family", style.fontFamily);
  }
  const before = getComputedStyle(element, "::before").content;
  const after = getComputedStyle(element, "::after").content;
  for (const [pseudo, content] of [["::before", before], ["::after", after]]) {
    if (content && content !== "none" && content !== "normal") {
      throw new Error(`${at} 使用了不支持的伪元素 ${pseudo}（v1 不支持生成内容）`);
    }
  }

  // Colors must be resolvable to the sRGB representation used by the renderer.
  cssColor(style.color, at, "color");

  if (style.backgroundColor !== "rgba(0, 0, 0, 0)") {
    cssColor(style.backgroundColor, at, "background-color");
    if (style.backgroundClip && style.backgroundClip !== "border-box") {
      throw unsupported(at, "background-clip", style.backgroundClip);
    }
  }
  const borderWidths = ["Top", "Right", "Bottom", "Left"].map((side) =>
    parsePx(style[`border${side}Width`], `border-${side.toLowerCase()}-width`, at),
  );
  const borderStyles = ["Top", "Right", "Bottom", "Left"].map((side) => style[`border${side}Style`]);
  const borderColors = ["Top", "Right", "Bottom", "Left"].map((side) => style[`border${side}Color`]);
  for (let index = 0; index < 4; index += 1) {
    if (borderStyles[index] !== "none" && borderStyles[index] !== "solid") {
      throw unsupported(at, "border-style", borderStyles[index]);
    }
    if (borderWidths[index] !== borderWidths[0]) {
      throw new Error(`${at} 的四边 border-width 必须一致（v1 只支持统一边框）`);
    }
    if (borderStyles[index] !== borderStyles[0]) {
      throw new Error(`${at} 的四边 border-style 必须一致（v1 只支持统一边框）`);
    }
    if (borderColors[index] !== borderColors[0]) {
      throw new Error(`${at} 的四边 border-color 必须一致（v1 只支持统一边框）`);
    }
  }
  if (borderWidths[0] > 0) cssColor(borderColors[0], at, "border-color");

  const radii = ["TopLeft", "TopRight", "BottomRight", "BottomLeft"].map((corner) =>
    parsePx(style[`border${corner}Radius`], `border-${corner.toLowerCase()}-radius`, at),
  );
  const widthValue = element.getBoundingClientRect().width;
  const heightValue = element.getBoundingClientRect().height;
  for (const radius of radii) {
    if (radius < 0 || radius > Math.min(widthValue, heightValue) / 2 + 0.5) {
      throw new Error(`${at} 的 border-radius 超出短边一半，v1 不支持浏览器自动缩放重叠圆角`);
    }
  }

  const overflowX = style.overflowX;
  const overflowY = style.overflowY;
  const clipped = (value) => value === "hidden" || value === "clip";
  // Replaced elements such as <img> report clipped overflow in Chromium for
  // their own replaced content; that is painted by Image corners, not a child
  // clipping group.
  if (tag !== "IMG") {
    if (overflowX !== overflowY && (clipped(overflowX) || clipped(overflowY))) {
      throw new Error(`${at} 只在一个方向 hidden/clip 的 overflow 暂不支持`);
    }
    if (overflowX !== "visible" && !clipped(overflowX)) {
      throw unsupported(at, "overflow", overflowX);
    }
    if (clipped(overflowX) && radii.some((radius) => radius > 0)) {
      throw new Error(`${at} 同时有 overflow hidden/clip 和圆角，v1 不支持圆角裁剪`);
    }
    if (style.overflowClipMargin && style.overflowClipMargin !== "0px") {
      throw unsupported(at, "overflow-clip-margin", style.overflowClipMargin);
    }
  }

  const inline = display === "inline";
  const hasBackground = style.backgroundColor !== "rgba(0, 0, 0, 0)";
  const hasBorder = borderWidths[0] > 0 || borderStyles[0] !== "none";
  if (inline && tag !== "IMG" && (hasBackground || hasBorder || radii.some((radius) => radius > 0))) {
    throw new Error(`${at} 是 inline，但设置了背景、边框或圆角；v1 中文档外框请使用 block/flex/inline-block`);
  }
  if (tag !== "IMG" && clipped(overflowX) && inline) {
    throw new Error(`${at} 是 inline 并设置了 overflow hidden/clip，v1 不支持`);
  }

  if (tag === "IMG") {
    if (hasBackground) throw new Error(`${at} 的 <img> 带背景色暂不支持；请把背景放到外层容器`);
    if (hasBorder) throw new Error(`${at} 的 <img> 带边框暂不支持；请把边框放到外层容器`);
    if (!ALLOWED_OBJECT_FIT.has(style.objectFit)) {
      throw unsupported(at, "object-fit", style.objectFit);
    }
  }
}

function normalizeTemplateWhitespace(container) {
  const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT);
  let node;
  while ((node = walker.nextNode())) {
    const style = getComputedStyle(node.parentElement);
    if (style.display === "none") continue;
    // Validation only allows normal/nowrap. Collapsing here mirrors the browser's
    // white-space processing while giving Rust the same text it is actually laying out.
    node.data = node.data.replace(/\s+/g, " ");
  }
}

function collectNode(node, rootRect, ops, imageAssets) {
  if (node.nodeType === Node.TEXT_NODE) {
    collectText(node, rootRect, ops);
    return;
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return;

  const element = node;
  const tag = element.tagName;
  const style = getComputedStyle(element);
  if (style.display === "none") return;
  if (tag === "BR") return;

  const rect = element.getBoundingClientRect();
  const bounds = rectRelativeTo(rect, rootRect);
  const radii = readRadii(style.borderTopLeftRadius, style.borderTopRightRadius, style.borderBottomRightRadius, style.borderBottomLeftRadius);
  const borderWidth = parsePx(style.borderTopWidth, "border-width");
  const borderStyle = style.borderTopStyle;
  const borderColor = cssColor(style.borderTopColor, "border-color", 0);
  const background = cssColor(style.backgroundColor, "background-color", 0);

  if (tag !== "IMG" && style.display !== "inline") {
    const hasFill = background.a > 0;
    const hasStroke = borderWidth > 0 && borderStyle !== "none" && borderColor.a > 0;
    if (hasFill || hasStroke) {
      ops.push({
        kind: "rect",
        bounds,
        radii,
        fill: hasFill ? background : null,
        stroke: hasStroke ? { width: borderWidth, color: borderColor } : null,
      });
    }
  }

  if (tag === "IMG") {
    const assetId = imageAssets?.get(element);
    if (!assetId) {
      throw new Error(`模板图片还没有登记为图片资源（${describeElement(element)}）`);
    }
    ops.push({
      kind: "image",
      bounds,
      radii,
      assetId,
      fit: style.objectFit,
    });
    return;
  }

  const children = [];
  for (const child of element.childNodes) {
    collectNode(child, rootRect, children, imageAssets);
  }

  const overflowX = style.overflowX;
  const clipped = overflowX === "hidden" || overflowX === "clip";
  if (clipped) {
    if (children.length === 0) return;
    const bw = parsePx(style.borderTopWidth, "border-width");
    const paddingBox = {
      x: bounds.x + bw,
      y: bounds.y + bw,
      width: Math.max(0, bounds.width - bw * 2),
      height: Math.max(0, bounds.height - bw * 2),
    };
    ops.push({ kind: "group", bounds: paddingBox, clip: true, children });
  } else {
    ops.push(...children);
  }
}

function collectText(node, rootRect, ops) {
  const text = node.data;
  if (!text || !text.trim()) return;
  const parent = node.parentElement;
  if (!parent) return;
  const style = getComputedStyle(parent);
  if (style.display === "none") return;
  const color = cssColor(style.color, "color", 0);
  const fontSize = parsePx(style.fontSize, "font-size");
  const bounds = textLineBounds(node, rootRect);
  for (const line of bounds) {
    if (!line.text) continue;
    ops.push({
      kind: "text",
      bounds: { x: line.x, y: line.y, width: line.width, height: line.height },
      text: line.text,
      fontSize,
      fontWeight: FONT_WEIGHT,
      color,
    });
  }
}

/** Returns the line boxes of a single text node and the substring rendered in each. */
function textLineBounds(node, rootRect) {
  const codePoints = Array.from(node.data);
  if (codePoints.length === 0) return [];
  const range = document.createRange();
  range.selectNodeContents(node);
  const rawRects = [...range.getClientRects()].filter((rect) => rect.width > 0 && rect.height > 0);
  if (rawRects.length === 0) return [];

  const lineRects = [];
  for (const rect of rawRects) {
    const sameLine = lineRects.find((line) => Math.abs(line.top - rect.top) < 1.5 && Math.abs(line.bottom - rect.bottom) < 2.5);
    if (sameLine) {
      sameLine.left = Math.min(sameLine.left, rect.left);
      sameLine.right = Math.max(sameLine.right, rect.right);
      sameLine.top = Math.min(sameLine.top, rect.top);
      sameLine.bottom = Math.max(sameLine.bottom, rect.bottom);
    } else {
      lineRects.push({
        left: rect.left,
        right: rect.right,
        top: rect.top,
        bottom: rect.bottom,
      });
    }
  }
  lineRects.sort((a, b) => a.top - b.top);

  const lineBoxes = [];
  let start = 0;
  const offsets = [0];
  for (const codePoint of codePoints) offsets.push(offsets[offsets.length - 1] + codePoint.length);

  for (let lineIndex = 0; lineIndex < lineRects.length; lineIndex += 1) {
    const line = lineRects[lineIndex];
    let end = codePoints.length;
    if (lineIndex < lineRects.length - 1) {
      let low = start + 1;
      let high = codePoints.length;
      let best = start;
      while (low <= high) {
        const mid = (low + high) >> 1;
        range.setStart(node, offsets[start]);
        range.setEnd(node, offsets[mid]);
        const box = range.getBoundingClientRect();
        if (box.bottom <= line.bottom + 0.75 && box.top >= line.top - 0.75) {
          best = mid;
          low = mid + 1;
        } else {
          high = mid - 1;
        }
      }
      end = best;
    }
    const raw = codePoints.slice(start, end).join("").replace(/^\s+/, "").replace(/\s+$/, "");
    if (raw) {
      lineBoxes.push({
        text: raw,
        x: line.left - rootRect.left,
        y: line.top - rootRect.top,
        width: line.right - line.left,
        height: line.bottom - line.top,
      });
    }
    start = end;
  }
  return lineBoxes;
}

function rectRelativeTo(rect, rootRect) {
  return {
    x: rect.left - rootRect.left,
    y: rect.top - rootRect.top,
    width: rect.width,
    height: rect.height,
  };
}

function readRadii(topLeft, topRight, bottomRight, bottomLeft) {
  return [topLeft, topRight, bottomRight, bottomLeft].map((radius) =>
    parsePx(radius, "border-radius"),
  );
}

function parsePx(value, prop, where) {
  if (value === "0") return 0;
  const match = /^(-?\d+(?:\.\d+)?)px$/.exec(value);
  if (!match) {
    throw new Error(`v1 只支持 px 长度，${where ? `${where} 的 ` : ""}${prop} 计算值为 \`${value}\``);
  }
  return Number(match[1]);
}

function cssColor(value, prop, where) {
  if (typeof value !== "string") {
    throw new Error(`无法解析 ${where ? `${where} 的 ` : ""}${prop} 颜色`);
  }
  const text = value.trim();
  if (text === "transparent") return { r: 0, g: 0, b: 0, a: 0 };
  const rgb = /^rgba?\((.+)\)$/i.exec(text);
  if (rgb) {
    const parts = rgb[1].includes(",")
      ? rgb[1].split(",").map((part) => part.trim())
      : rgb[1].replace("/", " ").split(/\s+/).filter(Boolean);
    if (parts.length === 3 || parts.length === 4) {
      const [r, g, b, a = "1"] = parts;
      const values = [r, g, b].map((part) => Number(part));
      const alpha = a.endsWith("%") ? Number(a.slice(0, -1)) / 100 : Number(a);
      if (
        values.every((part) => Number.isFinite(part) && part >= 0 && part <= 255) &&
        Number.isFinite(alpha) &&
        alpha >= 0 &&
        alpha <= 1
      ) {
        return { r: values[0] / 255, g: values[1] / 255, b: values[2] / 255, a: alpha };
      }
    }
  }
  throw new Error(`${prop} 的计算值 \`${value}\` 不是 v1 支持的 sRGB 颜色`);
}

function unsupported(at, prop, value) {
  return new Error(`${at} 使用了 v1 不支持的样式 ${prop}: ${value}`);
}

function assertEqual(at, prop, actual, expected) {
  if (actual !== expected) throw unsupported(at, prop, actual);
}

function describeElement(element) {
  const id = element.id ? `#${element.id}` : "";
  const className = [...element.classList].map((name) => `.${name}`).join("");
  return `<${element.tagName.toLowerCase()}${id}${className}>`;
}

function isOnlyFontFamily(value) {
  const first = value.split(",")[0].trim().replace(/^["']|["']$/g, "");
  return first === FONT_FAMILY;
}
