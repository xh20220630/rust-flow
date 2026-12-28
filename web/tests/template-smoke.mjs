#!/usr/bin/env node
/**
 * Real-browser smoke test for DOM node templates.
 *
 * Usage:
 *   node web/tests/template-smoke.mjs
 *
 * Requires a built `dist/` (run `trunk build` first), Google Chrome or Chromium,
 * and Node 22+ for the built-in WebSocket/fetch APIs. Screenshots are written
 * under the workspace `target/screenshots/` directory.
 */

import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import process from "node:process";

const ROOT = path.resolve(process.cwd());
const DIST = path.join(ROOT, "dist");
const OUT_DIR = path.join(ROOT, "target", "screenshots");
const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".ttf": "font/ttf",
  ".png": "image/png",
};
const TEST_PNG = fs.readFileSync(path.join(ROOT, "docs", "images", "flow-studio-sdk.png"));
const TEST_SVG = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32">' +
    '<rect width="32" height="32" rx="6" fill="#7c3aed"/>' +
    '<circle cx="16" cy="16" r="6" fill="#ffffff"/></svg>',
);

const chromePath = [
  process.env.CHROME_PATH,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((candidate) => candidate && fs.existsSync(candidate));
if (!chromePath) throw new Error("找不到 Chrome/Chromium；请设置 CHROME_PATH");

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const port = server.address().port;
      server.close(() => resolve(port));
    });
  });
}

function startStaticServer(port) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((request, response) => {
      const pathname = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
      if (pathname === "/__flow_test_image.png" || pathname === "/__flow_test_icon.svg") {
        response.writeHead(200, {
          "Content-Type": pathname.endsWith(".svg") ? "image/svg+xml" : "image/png",
          "Cache-Control": "no-store",
          "Cross-Origin-Resource-Policy": "same-origin",
        });
        response.end(pathname.endsWith(".svg") ? TEST_SVG : TEST_PNG);
        return;
      }
      const relative = pathname === "/" ? "index.html" : pathname.replace(/^\/+/, "");
      const file = path.resolve(DIST, relative);
      if (!file.startsWith(DIST)) {
        response.writeHead(403);
        response.end();
        return;
      }
      fs.readFile(file, (error, data) => {
        if (error) {
          response.writeHead(404);
          response.end();
          return;
        }
        response.writeHead(200, {
          "Content-Type": MIME[path.extname(file)] ?? "application/octet-stream",
          "Cache-Control": "no-store",
          "Cross-Origin-Opener-Policy": "same-origin",
          "Cross-Origin-Embedder-Policy": "require-corp",
        });
        response.end(data);
      });
    });
    server.once("error", reject);
    server.listen(port, "127.0.0.1", () => resolve(server));
  });
}

function startCorsImageServer(port) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((request, response) => {
      const pathname = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
      if (pathname !== "/__flow_test_image.png" && pathname !== "/__flow_test_no_cors.png") {
        response.writeHead(404);
        response.end();
        return;
      }
      const headers = {
        "Content-Type": "image/png",
        "Cache-Control": "no-store",
        "Cross-Origin-Resource-Policy": "cross-origin",
      };
      if (pathname === "/__flow_test_image.png") headers["Access-Control-Allow-Origin"] = "*";
      response.writeHead(200, headers);
      response.end(TEST_PNG);
    });
    server.once("error", reject);
    server.listen(port, "127.0.0.1", () => resolve(server));
  });
}

async function waitForDebugTarget(port, expectedUrl, timeoutMs = 30000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const page = targets.find(
        (target) =>
          target.type === "page" &&
          target.webSocketDebuggerUrl &&
          target.url.startsWith(expectedUrl),
      );
      if (page) return page;
    } catch {
      // Chrome may not be listening yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
  throw new Error("Chrome DevTools target 未就绪");
}

class Cdp {
  constructor(url) {
    this.nextId = 1;
    this.pending = new Map();
    this.events = [];
    this.socket = new WebSocket(url);
  }

  async connect() {
    await new Promise((resolve, reject) => {
      this.socket.addEventListener("open", resolve, { once: true });
      this.socket.addEventListener("error", reject, { once: true });
    });
    this.socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      if (message.id) {
        const pending = this.pending.get(message.id);
        if (!pending) return;
        this.pending.delete(message.id);
        if (message.error) pending.reject(new Error(`${pending.method}: ${message.error.message}`));
        else pending.resolve(message.result);
      } else {
        this.events.push(message);
      }
    });
    this.socket.addEventListener("close", () => {
      for (const pending of this.pending.values()) pending.reject(new Error("CDP socket closed"));
      this.pending.clear();
    });
  }

  call(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = this.nextId++;
      this.pending.set(id, { resolve, reject, method });
      this.socket.send(JSON.stringify({ id, method, params }));
    });
  }

  async evaluate(expression) {
    const result = await this.call("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    });
    if (result.exceptionDetails) {
      const description = result.exceptionDetails.exception?.description ?? result.exceptionDetails.text;
      throw new Error(`页面脚本异常：${description}`);
    }
    return result.result?.value;
  }

  close() {
    this.socket.close();
  }
}

async function capture(cdp, name) {
  let bytes;
  // A fresh headless GPU process can occasionally take a moment to present
  // its first frame; the blank page PNG is much smaller than a painted frame.
  for (let attempt = 0; attempt < 20; attempt += 1) {
    const shot = await cdp.call("Page.captureScreenshot", { format: "png", captureBeyondViewport: false });
    bytes = Buffer.from(shot.data, "base64");
    if (bytes.length > 12000) break;
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  const file = path.join(OUT_DIR, `${name}.png`);
  fs.writeFileSync(file, bytes);
  return file;
}

async function main() {
  if (!fs.existsSync(path.join(DIST, "index.html"))) {
    throw new Error("dist/index.html 不存在；请先运行 trunk build");
  }
  fs.mkdirSync(OUT_DIR, { recursive: true });

  const serverPort = await freePort();
  const corsPort = await freePort();
  const debugPort = await freePort();
  const server = await startStaticServer(serverPort);
  const corsServer = await startCorsImageServer(corsPort);
  const corsOrigin = `http://127.0.0.1:${corsPort}`;
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "flow-template-smoke-"));
  const url = `http://127.0.0.1:${serverPort}/`;
  const chrome = spawn(
    chromePath,
    [
      "--headless=new",
      `--remote-debugging-port=${debugPort}`,
      `--user-data-dir=${profile}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-features=Translate",
      "--hide-scrollbars",
      "--window-size=1440,900",
      "--enable-unsafe-swiftshader",
      url,
    ],
    { stdio: "ignore" },
  );

  let cdp;
  try {
    const target = await waitForDebugTarget(debugPort, url);
    cdp = new Cdp(target.webSocketDebuggerUrl);
    await cdp.connect();
    await cdp.call("Runtime.enable");
    await cdp.call("Page.enable");
    await cdp.call("Emulation.setDeviceMetricsOverride", {
      width: 1440,
      height: 900,
      deviceScaleFactor: 1,
      mobile: false,
    });

    let ready;
    for (let attempt = 0; attempt < 120; attempt += 1) {
      try {
        ready = await cdp.evaluate(`(async () => {
          const started = Date.now();
          while (!(globalThis.wasmBindings?.FlowSdk && globalThis.__FLOW_STUDIO_READY__)) {
            if (Date.now() - started > 90000) throw new Error("Flow Studio 初始化超时");
            await new Promise((resolve) => setTimeout(resolve, 100));
          }
          return { ready: true, url: location.href };
        })()`);
        break;
      } catch (error) {
        if (!/default execution context/i.test(String(error.message))) throw error;
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    }
    if (!ready) throw new Error("页面执行上下文未就绪");
    console.log("ready:", JSON.stringify(ready));

    const imageBytes = fs.readFileSync(path.join(ROOT, "docs", "images", "flow-studio-sdk.png")).toString("base64");
    const created = await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      sdk.clear();
      const assert = (condition, message) => {
        if (!condition) throw new Error("断言失败: " + message);
      };
      const close = (a, b) => Math.abs(a - b) < 0.01;
      const captures = { added: [], updated: [] };
      const rawAddNode = sdk.addNode.bind(sdk);
      const rawUpdateNode = sdk.updateNode.bind(sdk);
      sdk.addNode = (args) => {
        const id = rawAddNode(args);
        if (args.renderSpec) captures.added.push(args.renderSpec);
        return id;
      };
      sdk.updateNode = (id, args) => {
        const result = rawUpdateNode(id, args);
        if (args.renderSpec) captures.updated.push(args.renderSpec);
        return result;
      };
      globalThis.__flowSmoke = { sdk, assert, close, captures };

      const template = document.createElement("template");
      template.innerHTML = \`
        <style>
          .card {
            display: flex;
            gap: 12px;
            width: 100%;
            height: 100%;
            padding: 16px;
            background: #ffffff;
            border: 1px solid #e0e4ed;
            border-radius: 14px;
            color: #1a1d29;
          }
          .cover { width: 64px; height: 64px; object-fit: cover; border-radius: 8px; }
          .copy { flex: 1; display: flex; flex-direction: column; justify-content: center; }
          .title { font-size: 14px; line-height: 20px; color: #1a1d29; }
          .detail { font-size: 12px; line-height: 18px; color: #7b8397; }
        </style>
        <div class="card">
          <img class="cover" src="data:image/png;base64,${imageBytes}">
          <div class="copy">
            <div class="title" data-flow-bind="title">New prompt</div>
            <div class="detail" data-flow-bind="detail">Model and temperature</div>
          </div>
        </div>\`;
      globalThis.__flowSmoke.templateHtml = template.innerHTML;

      await sdk.defineNodeTemplate("llm-card", {
        source: template,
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
        defaultTitle: "New prompt",
        defaultDetail: "Model and temperature",
      });

      const id = await sdk.addTemplateNode({
        id: "draft",
        type: "llm",
        props: { title: "Draft reply", detail: "Claude · Support tone" },
        x: 420,
        y: 140,
      });
      const created = sdk.getGraph();
      const node = created.nodes.find((entry) => entry.id === id);
      assert(JSON.stringify(sdk.getNode(id)) === JSON.stringify(node), "别名查询结果应与整图一致");
      assert(JSON.stringify(sdk.getNode(node.nodeId)) === JSON.stringify(node), "内部 ID 查询结果应与整图一致");
      const definition = created.nodeTypes.find((entry) => entry.key === "llm");
      assert(JSON.stringify(sdk.getNodeType("llm")) === JSON.stringify(definition), "节点类型查询结果应与整图一致");
      assert(sdk.getNode("missing") === null && sdk.getNodeType("missing") === null, "未知节点或类型应返回 null");
      assert(node?.template === "llm-card", "节点应保存模板 ID");
      assert(node?.props.title === "Draft reply", "节点应保存模板 props");
      assert(node?.title === "Draft reply", "模板 props.title 应同步到 title");
      assert(node?.nodeId === "n1", "clear 后首个节点应使用稳定 nodeId n1");

      const spec = captures.added.at(-1);
      assert(
        spec?.version === 1,
        "renderSpec 版本应为 1（实际 " +
          spec?.version +
          "，字段 " +
          Object.keys(spec ?? {}).join(",") +
          "）",
      );
      assert(close(spec.width, 280) && close(spec.height, 104), "renderSpec 尺寸应与节点一致");
      assert(
        spec.ops.map((op) => op.kind).join(",") === "rect,image,text,text",
        "div > img + title + detail 应转换为 rect、image 和两个 text 图元，实际为 " +
          spec.ops.map((op) => op.kind).join(","),
      );
      const card = spec.ops[0];
      assert(close(card.bounds.width, 280) && close(card.bounds.height, 104), "卡片边界应填满节点");
      assert(card.radii.every((radius) => close(radius, 14)), "卡片圆角应为 14px");
      assert(card.stroke && close(card.stroke.width, 1), "卡片边框应为 1px");
      assert(card.fill && close(card.fill.r, 1) && close(card.fill.a, 1), "卡片背景应为白色");

      const image = spec.ops[1];
      assert(image.fit === "cover", "img 的 object-fit 应进入绘制描述");
      assert(image.radii.every((radius) => close(radius, 8)), "img 圆角应为 8px");
      assert(image.assetId.startsWith("img-"), "img 应引用已登记的内容寻址图片资源");
      assert(close(image.bounds.width, 64) && close(image.bounds.height, 64), "img 显示盒应为 64×64");

      const text = spec.ops.filter((op) => op.kind === "text");
      assert(text[0].text === "Draft reply" && text[0].fontSize === 14, "title 文本图元正确");
      assert(text[1].text === "Claude · Support tone" && text[1].fontSize === 12, "detail 文本图元正确");
      assert(text[0].bounds.x >= image.bounds.x + image.bounds.width, "文字应排在图片右侧");
      assert(text[1].bounds.y > text[0].bounds.y, "detail 应在 title 下方");

      let rawRejected = "";
      try {
        sdk.addNode({ type: "llm", title: "without spec" });
      } catch (error) {
        rawRejected = String(error.message);
      }
      assert(/addTemplateNode|renderSpec|模板/.test(rawRejected), "普通 addNode 不能绕过模板测量");

      sdk.fitView();
      sdk.clearSelection();
      return {
        id,
        node,
        nodeType: created.nodeTypes.find((type) => type.key === "llm"),
        viewport: sdk.getGraph().viewport,
        canvasRect: document.querySelector("canvas")?.getBoundingClientRect().toJSON(),
        dpr: devicePixelRatio,
        spec: {
          version: spec.version,
          width: spec.width,
          height: spec.height,
          ops: spec.ops.map((op) => (op.kind === "image" ? { ...op, assetId: "<image-asset>" } : op)),
        },
        rawRejected,
      };
    })()`);
    console.log("created:", JSON.stringify(created, null, 2));

    await new Promise((resolve) => setTimeout(resolve, 900));
    const before = await capture(cdp, "template-smoke-before");
    console.log("screenshot:", before);

    const updated = await cdp.evaluate(`(async () => {
      const { sdk, assert, captures } = globalThis.__flowSmoke;
      const result = await sdk.updateTemplateNode("draft", { props: { title: "Draft reply v2" } });
      assert(result === true, "updateTemplateNode 应返回 true");
      const spec = captures.updated.at(-1);
      const lines = spec.ops.filter((op) => op.kind === "text").map((op) => op.text);
      assert(lines.includes("Draft reply v2"), "更新后绘制描述应包含新标题");
      assert(!lines.includes("Draft reply"), "更新后绘制描述不应包含旧标题");
      const node = sdk.getGraph().nodes.find((entry) => entry.id === "draft");
      assert(node?.props.title === "Draft reply v2", "更新后 props 应同步");
      assert(node?.title === "Draft reply v2", "更新后的 props.title 应同步到 title");
      sdk.fitView();
      sdk.clearSelection();
      return { lines, node };
    })()`);
    console.log("updated:", JSON.stringify(updated, null, 2));

    await new Promise((resolve) => setTimeout(resolve, 900));
    const after = await capture(cdp, "template-smoke-after");
    console.log("screenshot:", after);

    const edgeCases = await cdp.evaluate(`(async () => {
      const { sdk, assert, captures } = globalThis.__flowSmoke;
      const corsOrigin = ${JSON.stringify(corsOrigin)};

      const wrapTemplate = document.createElement("template");
      wrapTemplate.innerHTML = \`
        <style>
          .wrap {
            width: 100%;
            height: 100%;
            padding: 8px;
            background: #ffffff;
            border: 1px solid #e0e4ed;
            overflow: hidden;
            font-size: 12px;
            line-height: 16px;
            color: #1a1d29;
          }
        </style>
        <div class="wrap" data-flow-bind="text">Default</div>\`;
      await sdk.defineNodeTemplate("wrap-card", {
        source: wrapTemplate,
        props: { text: { type: "string", default: "Default" } },
      });
      sdk.defineNodeType("wrap", {
        baseKind: "action",
        width: 180,
        height: 120,
        template: "wrap-card",
      });
      const wrapId = await sdk.addTemplateNode({
        id: "wrap",
        type: "wrap",
        props: { text: "One two three four five six seven eight nine ten eleven twelve thirteen" },
        x: 820,
        y: 140,
      });
      const longSpec = captures.added.at(-1);
      const flattenOps = (ops) =>
        ops.flatMap((op) => (op.kind === "group" ? flattenOps(op.children) : [op]));
      const clipGroup = longSpec.ops.find((op) => op.kind === "group");
      assert(
        clipGroup?.clip === true && clipGroup.bounds.width === 178 && clipGroup.bounds.height === 118,
        "overflow:hidden 应生成按 padding box 裁剪的 group",
      );
      const longLines = flattenOps(longSpec.ops).filter((op) => op.kind === "text");
      assert(longLines.length >= 2, "真实浏览器应把长文本拆成多个行片段");
      assert(
        longLines.map((op) => op.text).join(" ").startsWith("One two"),
        "拆行后的文本应保留原文开头",
      );
      const wrapResult = await sdk.updateTemplateNode(wrapId, { props: { text: "Short text" } });
      assert(wrapResult === true, "wrap 节点应可更新");
      const shortSpec = captures.updated.at(-1);
      const shortLines = flattenOps(shortSpec.ops).filter((op) => op.kind === "text");
      assert(shortLines.length === 1, "短文本应重新测量为单行");
      assert(shortLines[0].text === "Short text", "短文本内容正确");

      const badMotion = document.createElement("template");
      badMotion.innerHTML = \`
        <style>.bad { width: 100%; height: 100%; background: #fff; transform: rotate(3deg); }</style>
        <div class="bad">bad</div>\`;
      await sdk.defineNodeTemplate("bad-motion", { source: badMotion });
      sdk.defineNodeType("bad-motion-type", { width: 100, height: 100, template: "bad-motion" });
      let motionRejected = "";
      try {
        await sdk.addTemplateNode({ id: "bad", type: "bad-motion-type" });
      } catch (error) {
        motionRejected = String(error.message);
      }
      assert(motionRejected.includes("transform"), "不支持的 transform 必须阻止节点创建");
      assert(!sdk.getGraph().nodes.some((node) => node.id === "bad"), "失败的模板不应留下半成品节点");

      let tagRejected = "";
      try {
        await sdk.defineNodeTemplate("bad-tag", { source: "<section>x</section>" });
      } catch (error) {
        tagRejected = String(error.message);
      }
      assert(tagRejected.includes("<section>"), "白名单之外的标签必须在定义时拒绝");

      const sourceDataUrl = globalThis.__flowSmoke.templateHtml.match(/src="(data:image\\/[^"]+)"/)[1];
      const blobUrl = URL.createObjectURL(await (await fetch(sourceDataUrl)).blob());
      const imageSources = [
        "__flow_test_image.png",
        "/__flow_test_image.png",
        location.origin + "/__flow_test_image.png",
        "//" + location.host + "/__flow_test_image.png",
        blobUrl,
        sourceDataUrl,
        corsOrigin + "/__flow_test_image.png",
        "/__flow_test_icon.svg",
      ];
      const imageTags = imageSources
        .map((src) => '<img src="' + src.replace(/&/g, "&amp;").replace(/"/g, "&quot;") + '">')
        .join("");
      const addressTemplate = document.createElement("template");
      addressTemplate.innerHTML =
        "<style>" +
        ".grid { display: flex; flex-wrap: wrap; gap: 4px; width: 100%; height: 100%; padding: 4px; background: #ffffff; border: 1px solid #e0e4ed; }" +
        ".grid img { width: 20px; height: 20px; border-radius: 4px; object-fit: cover; }" +
        "</style>" +
        '<div class="grid">' + imageTags + "</div>";
      await sdk.defineNodeTemplate("image-addresses", { source: addressTemplate });
      sdk.defineNodeType("image-addresses-type", {
        baseKind: "action",
        width: 220,
        height: 50,
        template: "image-addresses",
      });
      const addressId = await sdk.addTemplateNode({
        id: "addresses",
        type: "image-addresses-type",
        x: 820,
        y: 300,
      });
      const addressSpec = captures.added.at(-1);
      const addressImages = addressSpec.ops.filter((op) => op.kind === "image");
      assert(addressImages.length === imageSources.length, "每个 <img> 都应生成一个图片图元");
      assert(
        addressImages.every((op) => typeof op.assetId === "string" && op.assetId.startsWith("img-") && !("src" in op)),
        "图片图元只能引用资源表 ID，不能把 URL 放进 NodeRenderSpec",
      );
      assert(
        new Set(addressImages.slice(0, 7).map((op) => op.assetId)).size === 1,
        "相对、绝对、协议相对、blob、data、CORS URL 应共享同一内容寻址资源",
      );
      assert(
        addressImages[7].assetId !== addressImages[0].assetId,
        "SVG 回退光栅化后的 PNG 应与原始 PNG 是不同的资源",
      );

      const badCorsTemplate = document.createElement("template");
      badCorsTemplate.innerHTML =
        "<style>img.bad-cors { width: 100%; height: 100%; object-fit: cover; }</style>" +
        '<img class="bad-cors" src="' + corsOrigin + '/__flow_test_no_cors.png">';
      await sdk.defineNodeTemplate("bad-cors", { source: badCorsTemplate });
      sdk.defineNodeType("bad-cors-type", {
        baseKind: "action",
        width: 40,
        height: 40,
        template: "bad-cors",
      });
      let corsRejected = "";
      try {
        await sdk.addTemplateNode({ id: "bad-cors", type: "bad-cors-type" });
      } catch (error) {
        corsRejected = String(error.message);
      }
      assert(/CORS/i.test(corsRejected), "没有 CORS 的跨域图片应给出明确错误");
      assert(!sdk.getGraph().nodes.some((node) => node.id === "bad-cors"), "CORS 失败不应留下节点");

      sdk.fitView();
      sdk.clearSelection();
      return {
        wrapId,
        addressId,
        addressImageCount: addressImages.length,
        addressAssetIds: [...new Set(addressImages.map((op) => op.assetId))],
        corsRejected,
        longLineCount: longLines.length,
        longLines: longLines.map((op) => op.text),
        shortLineCount: shortLines.length,
        motionRejected,
        tagRejected,
        nodeCount: sdk.getGraph().nodes.length,
      };
    })()`);
    console.log("edge cases:", JSON.stringify(edgeCases, null, 2));

    await new Promise((resolve) => setTimeout(resolve, 900));
    const wrapShot = await capture(cdp, "template-smoke-wrap");
    console.log("screenshot:", wrapShot);
    const wrapImage = fs.readFileSync(wrapShot).toString("base64");
    const paintedImagePixels = await cdp.evaluate(`(async () => {
      const binary = atob(${JSON.stringify(wrapImage)});
      const bytes = new Uint8Array(binary.length);
      for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
      const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
      const canvas = document.createElement("canvas");
      canvas.width = bitmap.width;
      canvas.height = bitmap.height;
      const context = canvas.getContext("2d", { willReadFrequently: true });
      context.drawImage(bitmap, 0, 0);
      const pixels = context.getImageData(0, 0, canvas.width, canvas.height).data;
      let purple = 0;
      for (let offset = 0; offset < pixels.length; offset += 4) {
        const red = pixels[offset];
        const green = pixels[offset + 1];
        const blue = pixels[offset + 2];
        if (red >= 100 && red <= 150 && green >= 35 && green <= 85 && blue >= 210) purple += 1;
      }
      return { width: canvas.width, height: canvas.height, purple };
    })()`);
    console.log("painted image pixels:", JSON.stringify(paintedImagePixels));
    if (paintedImagePixels.purple < 200) {
      throw new Error("图片地址矩阵中由浏览器转成 PNG 的 SVG 图标没有出现在画布上");
    }

    // DOM preview vs Rust canvas at exactly 1 flow unit per CSS pixel.
    // The editor is header 64px + sidebar 304px. `fit_to_content` expands the
    // 280×104 bounds by 8px before fitting, so 740×448 leaves a 436×384 canvas
    // and puts the node at zoom 1 with the normal 70px fit padding.
    await cdp.call("Emulation.setDeviceMetricsOverride", {
      width: 740,
      height: 448,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await new Promise((resolve) => setTimeout(resolve, 900));
    const parity = await cdp.evaluate(`(async () => {
      const { sdk, assert } = globalThis.__flowSmoke;
      sdk.clear();
      await sdk.addTemplateNode({
        id: "parity",
        type: "llm",
        props: { title: "Draft reply", detail: "Claude · Support tone" },
        x: 420,
        y: 140,
      });
      sdk.fitView();
      sdk.clearSelection();
      const graph = sdk.getGraph();
      const node = graph.nodes.find((entry) => entry.id === "parity");
      const viewport = graph.viewport;
      assert(
        Math.abs(viewport.zoom - 1) < 0.001,
        "1× 对照场景下 fitView 的缩放应为 1，实际为 " +
          viewport.zoom +
          " (innerWidth=" +
          innerWidth +
          ", innerHeight=" +
          innerHeight +
          ", dpr=" +
          devicePixelRatio +
          ")",
      );
      const canvasLeft = 0;
      const canvasTop = 64;
      return {
        viewport,
        node: { x: node.x, y: node.y, width: node.width, height: node.height },
        nodeRect: {
          x: canvasLeft + viewport.x + node.x * viewport.zoom,
          y: canvasTop + viewport.y + node.y * viewport.zoom,
          width: node.width * viewport.zoom,
          height: node.height * viewport.zoom,
        },
        innerWidth,
        innerHeight,
      };
    })()`);
    console.log("parity geometry:", JSON.stringify(parity, null, 2));
    await new Promise((resolve) => setTimeout(resolve, 900));
    const parityCanvas = await capture(cdp, "template-parity-canvas");
    console.log("screenshot:", parityCanvas);

    const preview = await cdp.evaluate(`(async () => {
      const state = globalThis.__flowSmoke;
      const { FLOW_TEMPLATE_BASE_CSS } = await import("/flow-dom.js");
      const preview = document.createElement("template");
      preview.innerHTML = state.templateHtml;
      let authorCss = "";
      for (const style of [...preview.content.querySelectorAll("style")]) {
        authorCss += style.textContent + "\\n";
        style.remove();
      }
      const node = state.sdk.getGraph().nodes.find((entry) => entry.id === "parity");
      for (const element of preview.content.querySelectorAll("[data-flow-bind]")) {
        const name = element.getAttribute("data-flow-bind");
        element.textContent = node.props[name];
      }
      const holder = document.createElement("div");
      holder.append(preview.content.cloneNode(true));
      const fontUrl = new URL("IBMPlexSans-Regular.ttf", location.href).href;
      const srcdoc =
        '<!doctype html><html><head>' +
        '<style>@font-face{font-family:"IBM Plex Sans";src:url("' + fontUrl + '");font-weight:400;font-style:normal;}</style>' +
        "<style>" + FLOW_TEMPLATE_BASE_CSS + "</style>" +
        "<style>" + authorCss + "</style>" +
        '</head><body style="margin:0;background:#f3f4f8">' +
        '<div class="flow-template-root" style="width:280px !important;height:104px !important">' + holder.innerHTML + "</div>" +
        "</body></html>";
      const iframe = document.createElement("iframe");
      iframe.id = "flow-dom-preview";
      iframe.style.cssText = "position:fixed;left:0;top:0;width:280px;height:104px;border:0;z-index:2147483647;background:#f3f4f8";
      iframe.srcdoc = srcdoc;
      await new Promise((resolve, reject) => {
        iframe.onload = resolve;
        iframe.onerror = reject;
        document.body.append(iframe);
      });
      await iframe.contentDocument.fonts.load('400 14px "IBM Plex Sans"');
      await iframe.contentDocument.fonts.ready;
      const root = iframe.contentDocument.querySelector(".flow-template-root");
      const rect = root.getBoundingClientRect();
      const title = iframe.contentDocument.querySelector(".title");
      const detail = iframe.contentDocument.querySelector(".detail");
      const image = iframe.contentDocument.querySelector("img");
      return {
        rootRect: rect.toJSON(),
        titleRect: title.getBoundingClientRect().toJSON(),
        detailRect: detail.getBoundingClientRect().toJSON(),
        imageRect: image.getBoundingClientRect().toJSON(),
        imageComplete: image.complete,
        color: getComputedStyle(title).color,
        fontFamily: getComputedStyle(title).fontFamily,
      };
    })()`);
    console.log("DOM preview:", JSON.stringify(preview, null, 2));
    await new Promise((resolve) => setTimeout(resolve, 400));
    const parityPreview = await capture(cdp, "template-parity-dom-preview");
    console.log("screenshot:", parityPreview);
    await cdp.evaluate('document.querySelector("#flow-dom-preview")?.remove()');

    const canvasImage = fs.readFileSync(parityCanvas).toString("base64");
    const domImage = fs.readFileSync(parityPreview).toString("base64");
    const pixelDiff = await cdp.evaluate(`(async () => {
      async function decode(base64) {
        const binary = atob(base64);
        const bytes = new Uint8Array(binary.length);
        for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
        return createImageBitmap(new Blob([bytes], { type: "image/png" }));
      }
      const nodeRect = ${JSON.stringify(parity.nodeRect)};
      const canvasBitmap = await decode(${JSON.stringify(canvasImage)});
      const domBitmap = await decode(${JSON.stringify(domImage)});
      const scratch = document.createElement("canvas");
      scratch.width = 280;
      scratch.height = 104;
      const context = scratch.getContext("2d", { willReadFrequently: true });
      context.drawImage(
        canvasBitmap,
        Math.round(nodeRect.x),
        Math.round(nodeRect.y),
        280,
        104,
        0,
        0,
        280,
        104,
      );
      const canvasPixels = context.getImageData(0, 0, 280, 104).data;
      context.clearRect(0, 0, 280, 104);
      context.drawImage(domBitmap, 0, 0, 280, 104, 0, 0, 280, 104);
      const domPixels = context.getImageData(0, 0, 280, 104).data;
      let sum = 0;
      let max = 0;
      let gt8 = 0;
      let gt16 = 0;
      let gt32 = 0;
      let gt64 = 0;
      for (let pixel = 0; pixel < 280 * 104; pixel += 1) {
        let pixelMax = 0;
        for (let channel = 0; channel < 3; channel += 1) {
          const offset = pixel * 4 + channel;
          const delta = Math.abs(canvasPixels[offset] - domPixels[offset]);
          sum += delta;
          pixelMax = Math.max(pixelMax, delta);
          max = Math.max(max, delta);
        }
        if (pixelMax > 8) gt8 += 1;
        if (pixelMax > 16) gt16 += 1;
        if (pixelMax > 32) gt32 += 1;
        if (pixelMax > 64) gt64 += 1;
      }
      return { total: 280 * 104, meanAbsPerChannel: sum / (280 * 104 * 3), max, gt8, gt16, gt32, gt64 };
    })()`);
    console.log("pixel diff (canvas vs DOM preview):", JSON.stringify(pixelDiff, null, 2));
    if (pixelDiff.meanAbsPerChannel > 2.0 || pixelDiff.gt64 > pixelDiff.total * 0.01) {
      throw new Error("DOM 预览与画布的差异超过第一版门禁，请检查关键差异像素");
    }

    const apiBoundaries = await cdp.evaluate(`(async () => {
      const { sdk, assert, captures } = globalThis.__flowSmoke;
      const titleResult = await sdk.updateTemplateNode("parity", { title: "Title-only override" });
      assert(titleResult === true, "title-only 更新应成功");
      let node = sdk.getGraph().nodes.find((entry) => entry.id === "parity");
      assert(node.title === "Title-only override", "title 更新应写入节点标题");
      assert(node.props.title === "Title-only override", "title 更新也应同步同名模板 prop");
      const titleSpec = captures.updated.at(-1);
      assert(
        titleSpec.ops.some((op) => op.kind === "text" && op.text === "Title-only override"),
        "title 变更后的绘制描述应包含新内容",
      );

      let directRejected = "";
      try {
        sdk.updateNode("parity", { title: "raw update" });
      } catch (error) {
        directRejected = String(error.message);
      }
      assert(
        /updateTemplateNode|renderSpec/.test(directRejected),
        "模板节点不能绕过测量直接 updateNode title",
      );

      const moved = sdk.updateNode("parity", { x: 500, y: 200 });
      assert(moved === true, "模板节点位置仍应可以通过同步 updateNode 移动");
      node = sdk.getGraph().nodes.find((entry) => entry.id === "parity");
      assert(node.x === 500 && node.y === 200, "移动后的坐标应写回文档");
      assert(node.props.title === "Title-only override", "移动不应丢失模板 props");

      const resized = await sdk.updateTemplateNode("parity", { width: 300, height: 120 });
      assert(resized === true, "模板节点应可重新测量新尺寸");
      const resizedSpec = captures.updated.at(-1);
      node = sdk.getGraph().nodes.find((entry) => entry.id === "parity");
      assert(node.width === 300 && node.height === 120, "尺寸更新应写回节点");
      assert(
        resizedSpec.width === 300 && resizedSpec.height === 120,
        "尺寸更新后的 renderSpec 应使用新的节点尺寸",
      );
      assert(
        resizedSpec.ops[0].bounds.width === 300 && resizedSpec.ops[0].bounds.height === 120,
        "width:100%; height:100% 的根卡片应随节点尺寸重新布局",
      );
      return { directRejected, resizedSpecSummary: { width: resizedSpec.width, height: resizedSpec.height } };
    })()`);
    console.log("api boundaries:", JSON.stringify(apiBoundaries, null, 2));

    await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      const { assert } = globalThis.__flowSmoke;
      let renderCount = 0;
      sdk.getGraph = () => { throw new Error("单节点操作不应导出整图"); };
      sdk.defineNodeType("local-vnode", {
        baseKind: "action", width: 220, height: 96,
        render({ data }) {
          renderCount++;
          return { type: "div", props: { style: { display: "flex" } }, children: [data.title] };
        },
      });
      const id = await sdk.addNode({ id: "one", type: "local-vnode", data: { title: "One" } });
      const moved = sdk.updateNode(id, { x: -128, y: 360 });
      assert(moved instanceof Promise && await moved, "VNode 移动应保留异步返回值");
      assert(renderCount === 1 && sdk.getNode(id).x === -128, "只改位置应复用渲染树");
      await sdk.updateNode(id, { data: { title: "Two" } });
      assert(renderCount === 2 && sdk.getNode(id).title === "Two", "修改 data 应刷新渲染树");
      sdk.removeNode(id);
      assert(sdk.getNode(id) === null, "删除后别名应失效");
    })()`);

    fs.writeFileSync(
      path.join(OUT_DIR, "template-parity.json"),
      JSON.stringify({ parity, preview, parityCanvas, parityPreview, pixelDiff, apiBoundaries }, null, 2),
    );

    const beforeBytes = fs.readFileSync(before);
    const afterBytes = fs.readFileSync(after);
    if (beforeBytes.equals(afterBytes)) {
      throw new Error("模板 props 更新前后截图完全一致，绘制没有随数据更新");
    }

    const errors = cdp.events.filter(
      (event) =>
        event.method === "Runtime.exceptionThrown" ||
        (event.method === "Runtime.consoleAPICalled" && event.params.type === "error"),
    );
    if (errors.length) {
      console.error("browser errors:", JSON.stringify(errors, null, 2));
      process.exitCode = 1;
    }
  } finally {
    cdp?.close();
    chrome.kill();
    server.close();
    corsServer.close();
    try {
      fs.rmSync(profile, { recursive: true, force: true });
    } catch {
      // Chrome may still be releasing its profile directory.
    }
  }
}

main().catch((error) => {
  console.error(error.stack ?? error);
  process.exitCode = 1;
});
