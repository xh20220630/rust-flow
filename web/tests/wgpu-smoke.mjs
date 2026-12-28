// 在 ?renderer=wgpu 预览页执行，独立检查浏览器的实际写入量。
export async function checkWgpu() {
  const canvas = document.querySelector("#gpu-canvas");
  const gpu = globalThis.GPUQueue?.prototype;
  if (!gpu || !canvas || document.querySelector("#engine").textContent !== "WebGPU") {
    throw Error("需要初始化完成的 WebGPU 预览");
  }
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const click = id => document.getElementById(id).click();
  const originalBuffer = gpu.writeBuffer;
  const originalTexture = gpu.writeTexture;
  const result = [];
  let written = 0, textures = 0;
  gpu.writeBuffer = function(buffer, offset, src, start = 0, length) {
    const unit = src.BYTES_PER_ELEMENT || 1;
    written += length == null ? src.byteLength - start * unit : length * unit;
    return originalBuffer.apply(this, arguments);
  };
  gpu.writeTexture = function() {
    textures++;
    return originalTexture.apply(this, arguments);
  };
  try {
    for (const scene of ["sample", "stress"]) {
      const stress = scene === "stress";
      textures = 0;
      click(scene);
      await frame();
      if (textures !== (stress ? 0 : 1)) throw Error("图集提交次数与当前细节层级不符");
      const r = canvas.getBoundingClientRect();
      const padding = Math.max(18, Math.min(84, r.width * 0.055));
      const zoom = Math.max(0.05, Math.min(3, (r.width - padding * 2) / (stress ? 17372 : 1226),
        (r.height - padding * 2) / (stress ? 5396 : 298)));
      const x = r.x + r.width / 2 + (stress ? 136 : -165) * zoom;
      const y = r.y + r.height / 2 + (stress ? 68 : -100) * zoom;
      const point = (type, dx, button) => canvas.dispatchEvent(new PointerEvent(type, {
        pointerId: 1, pointerType: "mouse", button, clientX: x + dx, clientY: y, bubbles: true,
      }));
      for (const action of ["drag", "pan", "zoom"]) {
        const button = action === "pan" ? 1 : 0;
        if (action !== "zoom") {
          point("pointerdown", 0, button);
          await frame();
        }
        written = textures = 0;
        for (let i = 1; i <= 12; i++) {
          if (action === "zoom") click(i % 2 ? "plus" : "minus");
          else point("pointermove", i * 2, button);
          await frame();
        }
        if (action !== "zoom") point("pointerup", 24, button);
        const expected = action === "drag" ? (stress ? 240 : 144) : 32;
        result.push({ scene, action, bytesPerFrame: written / 12, textures });
        if (written !== expected * 12 || textures !== 0) throw Error(JSON.stringify(result));
      }
    }
    return result;
  } finally {
    gpu.writeBuffer = originalBuffer;
    gpu.writeTexture = originalTexture;
    click("sample");
  }
}
