import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const npm = process.env.npm_execpath;
if (!npm) throw Error("请运行 npm run test:frameworks");
const run = (cwd, ...args) => execFileSync(process.execPath, [npm, ...args], { cwd, stdio: "inherit" });
run(root, "run", "pack:web");
const work = mkdtempSync(join(realpathSync.native(tmpdir()), "rust-canvas-smoke-"));
try {
  const example = join(root, "examples/frameworks");
  const app = join(work, "examples/frameworks");
  mkdirSync(app, { recursive: true });
  mkdirSync(join(work, "artifacts"));
  for (const file of readdirSync(example, { withFileTypes: true })) {
    if (file.isFile() && file.name !== "package-lock.json")
      copyFileSync(join(example, file.name), join(app, file.name));
  }
  for (const name of ["core", "react", "vue"]) {
    const { default: pkg } = await import("../packages/" + name + "/package.json", {
      with: { type: "json" },
    });
    const file = pkg.name + "-" + pkg.version + ".tgz";
    copyFileSync(join(root, "artifacts", file), join(work, "artifacts", file));
  }
  run(app, "install", "--no-audit", "--no-fund", "--ignore-scripts");
  run(app, "run", "build");
  run(app, "test");
  copyFileSync(join(app, "dist/demo.html"), join(root, "artifacts/rust-canvas-engine-demo.html"));
} finally {
  rmSync(work, { recursive: true, force: true, maxRetries: 3 });
}
