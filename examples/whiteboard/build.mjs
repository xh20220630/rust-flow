import { readFile, readdir, writeFile } from "node:fs/promises";
import { brotliCompressSync, constants } from "node:zlib";
import { join } from "node:path";
import { home, here, dependency } from "./paths.mjs";

const engineFiles = await readdir(join(home, "engine"));
const moduleName = engineFiles.find((name) => name.endsWith(".js") && name !== "bootstrap.js");
const wasmName = engineFiles.find((name) => name.endsWith(".wasm"));
if (!moduleName || !wasmName) throw Error("请先编译白板 WASM");

const binary = join(home, "engine", wasmName);
await writeFile(
  binary + ".br",
  brotliCompressSync(await readFile(binary), {
    params: { [constants.BROTLI_PARAM_QUALITY]: 5 },
  }),
);
const loader = await dependency("esbuild").transform(
  await readFile(join(here, "bootstrap.js"), "utf8"),
  {
    minify: true,
    target: "es2022",
    define: {
      ENGINE_JS: JSON.stringify("/engine/" + moduleName),
      ENGINE_WASM: JSON.stringify("/engine/" + wasmName),
    },
  },
);
await writeFile(join(home, "engine", "bootstrap.js"), loader.code);

// 仅挂接固定版本的静态绘制循环。导出、缩略图、交互层和对照包保持原样。
function hookRenderer(source) {
  function inject(marker, replacement) {
    if (source.split(marker).length !== 2) throw Error("Excalidraw 0.18.1 接口不匹配 " + marker);
    source = source.replace(marker, () => replacement);
  }
  const start = "p.scale(a.zoom.value,a.zoom.value),d&&g7(";
  const replay =
    "()=>dp({canvas:e,rc:t,elementsMap:n,allElementsMap:r,visibleElements:o,scale:i,appState:a,renderConfig:s})";
  inject(start, "if(!c&&globalThis.__flow?.begin(p,a,i," + replay + "))return;" + start);
  const reset = "o.filter(E=>!gt(E)).forEach(E=>{try{";
  const embedded = "o.filter(E=>gt(E)).forEach(E=>{try{";
  const pending = "s.pendingFlowchartNodes?.forEach(E=>{try{";
  for (const marker of [reset, embedded, pending])
    inject(marker, marker + "globalThis.__flow?.clip(p,null);");
  const clip = "ip=(e,t,n,r)=>{t.translate(e.x+r.scrollX";
  inject(
    clip,
    "ip=(e,t,n,r)=>{globalThis.__flow?.clip(t,e,Pe.radius/r.zoom.value);t.translate(e.x+r.scrollX",
  );
  const bound = 'let b=oe(e,t),E=document.createElement("canvas"),g=E.getContext("2d");if(ee(e)&&b){';
  inject(
    bound,
    'let b=oe(e,t),E,g;if(ee(e)&&b){E=document.createElement("canvas");g=E.getContext("2d");',
  );
  const raster = "let U=K1(e,t,o,n,r);";
  inject(raster, "let U=globalThis.__flow?.raster(e,t,o,n,r,K1)??K1(e,t,o,n,r);");
  const blit = ";t.save(),t.scale(1/window.devicePixelRatio,1/window.devicePixelRatio);let b=oe(i,o)";
  inject(
    blit,
    ";if(globalThis.__flow?.sprite(e,t,d,c,l,U,a,ee(i)&&!!oe(i,o),'scale'in i&&!O1(i,n)))return" + blit,
  );
  const end = "},x7=pd(e=>{dp(e)}";
  inject(end, ";if(!c)globalThis.__flow?.end(p," + replay + ")" + end);
  return source;
}

for (const mode of ["original", "flow"]) {
  let patched = false;
  const gpu = mode === "flow";
  await dependency("esbuild").build({
    entryPoints: [join(here, "app.jsx")],
    nodePaths: [join(home, "node_modules")],
    conditions: ["production"],
    external: ["/engine/*"],
    bundle: true,
    minify: true,
    splitting: true,
    format: "esm",
    target: "es2022",
    outdir: join(home, "public", mode),
    define: {
      "process.env.NODE_ENV": '"production"',
      FLOW_GPU: String(gpu),
    },
    loader: { ".woff2": "file", ".woff": "file", ".ttf": "file", ".svg": "file", ".png": "file" },
    plugins: gpu
      ? [
          {
            name: "flow-static-layer",
            setup(build) {
              build.onLoad({ filter: /chunk-K2UTITRG\.js$/ }, async ({ path }) => {
                const contents = hookRenderer(await readFile(path, "utf8"));
                patched = true;
                return { contents, loader: "js" };
              });
            },
          },
        ]
      : [],
  });
  if (gpu && !patched) throw Error("没有找到 Excalidraw 的静态渲染入口");
  console.log("已构建", mode);
}
