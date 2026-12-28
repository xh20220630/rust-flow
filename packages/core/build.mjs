import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import { homedir, tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const root = fileURLToPath(new URL("../../", import.meta.url));
const pkg = JSON.parse(readFileSync(join(here, "package.json"), "utf8"));
// 重映射 Rust 错误位置中的本机路径，避免把开发者的目录写入公开的 WASM。
const rustflags = process.env.CARGO_ENCODED_RUSTFLAGS?.split("\x1f") ??
  process.env.RUSTFLAGS?.split(/\s+/).filter(Boolean) ?? [];
const env = {
  ...process.env,
  CARGO_ENCODED_RUSTFLAGS: [
    ...rustflags,
    `--remap-path-prefix=${homedir()}=/build`,
    `--remap-path-prefix=${realpathSync(root)}=/rust-canvas-engine`,
  ].join("\x1f"),
};
const cargo = (...args) =>
  execFileSync("cargo", args, {
    cwd: root,
    env,
    stdio: ["ignore", "pipe", "inherit"],
    encoding: "utf8",
  });
const metadata = JSON.parse(cargo("metadata", "--locked", "--no-deps", "--format-version", "1"));
const crate = metadata.packages.find((p) => p.name === "flow-web-canvas");
if (crate.version !== pkg.version) throw new Error("请同步 Rust 和 npm 的版本号");
const version = readFileSync(join(root, "Cargo.lock"), "utf8").match(
  /name = "wasm-bindgen"\s+version = "([^"]+)"/,
)[1];
const cached = join(
  process.env.LOCALAPPDATA || "",
  "trunkrs",
  "trunk",
  "cache",
  "wasm-bindgen-" + version,
  "wasm-bindgen.exe",
);
const bindgen =
  process.env.WASM_BINDGEN ||
  (process.platform === "win32" && existsSync(cached) ? cached : "wasm-bindgen");
if (execFileSync(bindgen, ["--version"], { encoding: "utf8" }).trim() !== "wasm-bindgen " + version) {
  throw Error("需要 wasm-bindgen-cli " + version);
}
const target = "wasm32-unknown-unknown";
cargo("build", "--locked", "--release", "--target", target, "-p", crate.name);
const wasm = join(metadata.target_directory, target, "release", "flow_web_canvas.wasm");
const temp = realpathSync(tmpdir());
const stage = mkdtempSync(join(temp, "rust-canvas-bindings-"));
try {
  execFileSync(
    bindgen,
    [
      "--target",
      "web",
      "--no-typescript",
      "--omit-default-module-path",
      "--out-dir",
      stage,
      "--out-name",
      "engine",
      wasm,
    ],
    { stdio: "inherit" },
  );
  const js = readFileSync(join(stage, "engine.js"), "utf8");
  const data = readFileSync(join(stage, "engine_bg.wasm"));
  // 打包器可能重写依赖目录。二进制随懒加载模块交付，不要求宿主配置静态资源路径。
  writeFileSync(
    join(here, "engine.js"),
    js + "\nexport const binary = " + JSON.stringify(data.toString("base64")) + ";\n",
  );
  copyFileSync(join(root, "crates/flow-design/LICENSE-APACHE"), join(here, "LICENSE-APACHE"));
  console.log(pkg.name, "WASM", data.length, "bytes");
} finally {
  if (dirname(stage) === temp && basename(stage).startsWith("rust-canvas-bindings-")) {
    rmSync(stage, { recursive: true, force: true });
  }
}
