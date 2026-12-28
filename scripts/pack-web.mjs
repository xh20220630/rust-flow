import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const artifacts = join(root, "artifacts");
const core = join(root, "packages/core");
const npm = process.env.npm_execpath;
if (!npm) throw Error("请从仓库根目录运行 npm run pack:web");
mkdirSync(artifacts, { recursive: true });

function pack(cwd) {
  execFileSync(
    process.execPath,
    [npm, "pack", "--workspaces=false", "--ignore-scripts", "--pack-destination", artifacts],
    { cwd, stdio: "inherit" },
  );
}

function copyPackage(src, dest) {
  const pkg = JSON.parse(readFileSync(join(src, "package.json"), "utf8"));
  mkdirSync(dest, { recursive: true });
  for (const file of pkg.files) {
    const from = file === "LICENSE-APACHE" ? core : src;
    copyFileSync(join(from, file), join(dest, file));
  }
  copyFileSync(join(src, "package.json"), join(dest, "package.json"));
  return pkg;
}

execFileSync(process.execPath, ["build.mjs"], { cwd: core, stdio: "inherit" });
pack(core);
// 本地归档自带尚未发布的核心包。常规 npm 发布仍使用 dependencies 共享核心。
const stage = mkdtempSync(join(tmpdir(), "rust-canvas-pack-"));
try {
  for (const framework of ["react", "vue"]) {
    const dest = join(stage, framework);
    const pkg = copyPackage(join(root, "packages", framework), dest);
    const engine = copyPackage(core, join(dest, "node_modules/rust-canvas-engine"));
    if (pkg.dependencies[engine.name] !== "^" + engine.version) throw Error("请同步核心包版本");
    pkg.bundleDependencies = [engine.name];
    delete pkg.scripts;
    writeFileSync(join(dest, "package.json"), JSON.stringify(pkg, null, 2) + "\n");
    pack(dest);
  }
} finally {
  rmSync(stage, { recursive: true, force: true });
}
