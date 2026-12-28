#!/usr/bin/env node
/**
 * 自定义节点示例的真实浏览器验证。
 *
 * 运行前先 `trunk build`，然后：
 *   node web/tests/custom-node-example-smoke.mjs
 * 需要本机 Chrome/Chromium（可用 CHROME_PATH 指定）和 Node 22+。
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
  ".wasm": "application/wasm",
  ".ttf": "font/ttf",
  ".png": "image/png",
};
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

async function waitForTarget(port, timeoutMs = 30000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const page = targets.find((target) => target.type === "page" && target.webSocketDebuggerUrl);
      if (page) return page;
    } catch {
      // Chrome 还没有开始监听 DevTools。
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
      throw new Error(
        `页面脚本异常：${result.exceptionDetails.exception?.description ?? result.exceptionDetails.text}`,
      );
    }
    return result.result?.value;
  }

  close() {
    this.socket.close();
  }
}

async function capture(cdp, name) {
  let bytes;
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

async function waitForPageContext(cdp) {
  for (let attempt = 0; attempt < 120; attempt += 1) {
    try {
      return await cdp.evaluate(`(async () => {
        const started = Date.now();
        while (!(globalThis.wasmBindings?.FlowSdk && globalThis.__FLOW_STUDIO_READY__)) {
          if (Date.now() - started > 90000) throw new Error("Flow Studio 初始化超时");
          await new Promise((resolve) => setTimeout(resolve, 100));
        }
        return { ready: true, url: location.href };
      })()`);
    } catch (error) {
      if (!/default execution context/i.test(String(error.message))) throw error;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  }
  throw new Error("页面执行上下文未就绪");
}

async function main() {
  if (!fs.existsSync(path.join(DIST, "index.html"))) {
    throw new Error("dist/index.html 不存在；请先运行 trunk build");
  }
  fs.mkdirSync(OUT_DIR, { recursive: true });
  const pageUrl = "/?example=custom-node";
  const serverPort = await freePort();
  const debugPort = await freePort();
  const server = await startStaticServer(serverPort);
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "flow-example-smoke-"));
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
      ...(process.env.FLOW_CHROME_PROXY ? [`--proxy-server=${process.env.FLOW_CHROME_PROXY}`] : []),
      `http://127.0.0.1:${serverPort}${pageUrl}`,
    ],
    { stdio: "ignore" },
  );

  let cdp;
  try {
    const target = await waitForTarget(debugPort);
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
    console.log("ready:", JSON.stringify(await waitForPageContext(cdp)));

    const state = await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      const started = Date.now();
      while (true) {
        const errorPanel = [...document.querySelectorAll("pre")]
          .map((element) => element.textContent)
          .find((text) => text?.includes("自定义节点示例启动失败"));
        if (errorPanel) throw new Error(errorPanel);
        const graph = sdk.getGraph();
        if (graph.nodes.length === 3 && graph.edges.length === 2) {
          return {
            title: document.title,
            nodes: graph.nodes.map((node) => ({
              id: node.id,
              type: node.type,
              title: node.title,
              detail: node.detail,
              template: node.template,
              props: node.props,
              kind: node.kind,
              width: node.width,
              height: node.height,
            })),
            edges: graph.edges,
            selection: graph.selection,
            nodeTypes: graph.nodeTypes
              .filter((type) => type.key.startsWith("image-"))
              .map((type) => ({ key: type.key, template: type.template, baseKind: type.baseKind })),
            exampleApi: typeof globalThis.FlowExample?.customNode?.run,
            viewport: graph.viewport,
          };
        }
        if (Date.now() - started > 60000) {
          throw new Error("自定义节点示例启动超时：" + JSON.stringify(sdk.getGraph().nodes.map((node) => node.id)));
        }
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
    })()`);
    console.log(JSON.stringify(state, null, 2));
    const expectedTitles = ["采集图片", "视觉理解", "输出结果"];
    if (state.title !== "Flow Studio · 自定义节点示例") throw new Error("示例页面标题不正确");
    if (JSON.stringify(state.nodes.map((node) => node.title)) !== JSON.stringify(expectedTitles)) {
      throw new Error("示例节点标题不正确");
    }
    if (state.edges.map((edge) => edge.label).join(",") !== "图像数据,识别结果") {
      throw new Error("示例连线标签不正确");
    }
    if (!state.nodes.every((node) => node.template === "__dom_renderer__")) {
      throw new Error("示例节点都应使用 React-Flow 风格 renderer（VNode 渲染树）");
    }
    if (!state.nodes[0].props.image.startsWith("https://fastly.picsum.photos/id/1055/")) {
      throw new Error("第一张卡片应通过远程 Lorem Picsum src 加载图片");
    }
    if (!state.nodes[1].props.image.startsWith("/") || !state.nodes[2].props.image.startsWith("/")) {
      throw new Error("另外两张卡片应保留本地 src 图片");
    }
    if (state.selection.nodes[0] !== "analyze") throw new Error("默认应选中中间的「视觉理解」节点");

    await new Promise((resolve) => setTimeout(resolve, 1500));
    const screenshot = await capture(cdp, "custom-node-example");
    console.log("screenshot:", screenshot);
    fs.writeFileSync(path.join(OUT_DIR, "custom-node-example.json"), JSON.stringify(state, null, 2));

    // 更新 data 与尺寸：render(data) 会重新生成 VNode，Rust 重新布局并把长标题
    // 换行、拉伸根盒子；不是把一张新的浏览器测量结果塞回旧布局。
    const reflow = await cdp.evaluate(`(async () => {
      const sdk = await FlowSDK.create();
      const updated = await sdk.updateNode("capture", {
        height: 336,
        data: {
          stage: "01 · 等待视觉理解",
          title: "上传一张需要识别主体、场景与关键信息的图片",
        },
      });
      sdk.fitView();
      const node = sdk.getGraph().nodes.find((entry) => entry.id === "capture");
      return { updated, node };
    })()`);
    console.log(
      "reflow:",
      JSON.stringify(
        {
          updated: reflow.updated,
          title: reflow.node.title,
          width: reflow.node.width,
          height: reflow.node.height,
          props: reflow.node.props,
        },
        null,
        2,
      ),
    );
    if (reflow.updated !== true) throw new Error("updateNode(data) 应返回 true");
    if (reflow.node.width !== 328 || reflow.node.height !== 336) {
      throw new Error("更新后的节点尺寸不正确");
    }
    if (!reflow.node.title.includes("需要识别主体")) throw new Error("render(data) 更新后标题未同步");
    if (!reflow.node.props.image?.startsWith("https://fastly.picsum.photos/id/1055/")) {
      throw new Error("局部更新 data 时应保留未修改的 image 值");
    }
    await new Promise((resolve) => setTimeout(resolve, 1200));
    const reflowScreenshot = await capture(cdp, "custom-node-example-reflow");
    console.log("reflow screenshot:", reflowScreenshot);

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
    try {
      fs.rmSync(profile, { recursive: true, force: true });
    } catch {}
  }
}

main().catch((error) => {
  console.error(error.stack ?? error);
  process.exitCode = 1;
});
