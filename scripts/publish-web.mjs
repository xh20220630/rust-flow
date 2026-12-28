import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const folder = resolve(process.argv[2] ?? "artifacts");
const publish = process.argv.includes("--publish");
const registry = "https://registry.npmjs.org/";
const engine = "rust-canvas-engine";
const stable = /^\d+\.\d+\.\d+$/;
const env = process.env;
const integrityOf = (bytes) => "sha512-" + createHash("sha512").update(bytes).digest("base64");

if (publish && (
  env.GITHUB_WORKFLOW_REF !== "xh20220630/rust-flow/.github/workflows/publish-npm.yml@refs/heads/master" ||
  env.GITHUB_EVENT_NAME !== "workflow_dispatch" || !env.ACTIONS_ID_TOKEN_REQUEST_URL
)) throw Error("请通过 master 的 publish-npm.yml 触发发布");

async function latest(name) {
  const response = await fetch(registry + name + "/latest", { signal: AbortSignal.timeout(15000) });
  if (!response.ok) throw Error(name + " npm HTTP " + response.status);
  const pkg = await response.json();
  if (pkg.name !== name || !stable.test(pkg.version)) throw Error(name + " 的 latest 版本异常");
  return pkg;
}

async function verifyUpload(name, version, expected) {
  // npm 元数据和 CDN 归档可能先后生效。等按包名安装能用，再发布依赖它的包。
  const deadline = Date.now() + 10 * 60_000;
  while (Date.now() < deadline) {
    const remote = await latest(name);
    if (remote.version === version) {
      if (remote.dist.integrity !== expected) throw Error(name + " npm 元数据校验失败");
      const url = registry + name + "/-/" + name + "-" + version + ".tgz";
      const response = await fetch(url, { signal: AbortSignal.timeout(30000) });
      if (response.ok) {
        if (integrityOf(await response.bytes()) !== expected) throw Error(name + " 公开归档校验失败");
        console.log(name, version, "已上线，SHA-512 一致");
        return;
      }
      if (response.status !== 404) throw Error(name + " 下载失败 HTTP " + response.status);
    }
    await delay(10_000);
  }
  throw Error(name + " 等待 npm 上线超时，请先核对仓库版本");
}

const files = readdirSync(folder);
const plan = [];
for (const name of [engine, engine + "-react", engine + "-vue"]) {
  const matches = files.filter((file) => file.startsWith(name + "-") &&
    /^\d+\.\d+\.\d+\.tgz$/.test(file.slice(name.length + 1)));
  if (matches.length !== 1) throw Error(name + " 需要唯一的正式版归档");
  const file = resolve(folder, matches[0]);
  const pkg = JSON.parse(execFileSync("tar", ["-xOf", file, "package/package.json"], { encoding: "utf8" }));
  if (pkg.name !== name || matches[0] !== name + "-" + pkg.version + ".tgz" ||
      pkg.bundleDependencies || pkg.bundledDependencies || pkg.private) {
    throw Error("请使用 npm pack --workspaces 生成公开发行包 " + name);
  }
  const current = await latest(name);
  if (pkg.version === current.version) {
    console.log(name, current.version, "已发布，跳过");
    continue;
  }
  if (pkg.version.localeCompare(current.version, "en", { numeric: true }) <= 0)
    throw Error(name + " 不能回退 latest 版本");
  console.log(name, current.version, "→", pkg.version);
  plan.push({ name, version: pkg.version, file });
}

if (!publish) {
  console.log("仅检查发布计划，未上传文件");
} else {
  for (const { name, version, file } of plan) {
    const integrity = integrityOf(readFileSync(file));
    execFileSync("npm", [
      "publish", file, "--access=public", "--tag=latest", "--ignore-scripts",
      "--workspaces=false", "--registry=" + registry,
    ], { stdio: "inherit" });
    await verifyUpload(name, version, integrity);
  }
}
