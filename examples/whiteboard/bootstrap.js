// 在编辑器依赖下载和解析期间启动 WebGPU。失败时由编辑器走原版画布。
window.flowEngine = (async () => {
  if (!navigator.gpu) throw Error("当前浏览器没有 WebGPU");
  const start = performance.now();
  const [module, response] = await Promise.all([import(ENGINE_JS), fetch(ENGINE_WASM)]);
  if (!response.ok) throw Error("无法加载白板 WASM");
  await module.default({ module_or_path: response });
  const loaded = performance.now();
  const canvas = document.createElement("canvas");
  const ready = module.Whiteboard.create(canvas).then(
    (gpu) => ({ gpu, gpuMs: performance.now() - loaded }),
    (error) => ({ error }),
  );
  return { canvas, ready, limits: module.Whiteboard, wasmMs: loaded - start };
})().catch((error) => ({ error }));
