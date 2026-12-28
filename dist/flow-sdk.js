/**
 * Flow Studio 的浏览器侧 SDK 入口。
 *
 * WASM 文件加载和 Flow Studio 初始化是两步异步过程；`createFlowSdk` 会等待
 * `flow-studio-ready` 事件后返回真正持有 WASM API 的 `FlowSdk` 实例。
 */

import { attachDocuments, startDocuments } from "./flow-document.js";
import { attachFlowTemplates } from "./flow-dom.js";
import { attachNodeRenderers } from "./flow-render.js";

const READY_EVENT = "flow-studio-ready";

/**
 * 等待 WASM 绑定和 Flow Studio 画布准备完成。
 *
 * @param {number} [timeoutMs=15000] 最长等待时间，单位为毫秒。
 * @returns {Promise<void>}
 */
export function whenFlowSdkReady(timeoutMs = 15000) {
  return new Promise((resolve, reject) => {
    const isReady = () =>
      Boolean(globalThis.wasmBindings?.FlowSdk && globalThis.__FLOW_STUDIO_READY__);
    if (isReady()) {
      resolve();
      return;
    }

    let timer;
    const finish = () => {
      cleanup();
      resolve();
    };
    const cleanup = () => {
      globalThis.removeEventListener(READY_EVENT, finish);
      globalThis.clearTimeout(timer);
    };
    globalThis.addEventListener(READY_EVENT, finish, { once: true });
    timer = globalThis.setTimeout(() => {
      cleanup();
      reject(new Error("等待 Flow Studio 就绪超时，请确认 WASM 构建已完成加载"));
    }, timeoutMs);
  });
}

/**
 * 创建并返回可用的 `FlowSdk` 实例。
 *
 * @param {{ timeoutMs?: number }} [options] 等待初始化选项。
 * @returns {Promise<object>} 由 WASM 导出的 FlowSdk 实例。
 */
export async function createFlowSdk(options = {}) {
  await whenFlowSdkReady(options.timeoutMs ?? 15000);
  await startDocuments();
  const sdk = new globalThis.wasmBindings.FlowSdk();
  return attachDocuments(attachNodeRenderers(attachFlowTemplates(sdk)));
}

const FlowSDK = Object.freeze({
  create: createFlowSdk,
  whenReady: whenFlowSdkReady,
});

globalThis.FlowSDK = FlowSDK;

export default FlowSDK;
