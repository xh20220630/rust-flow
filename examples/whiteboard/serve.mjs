import { createServer } from "node:http";
import { createReadStream } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { join, resolve, extname, sep } from "node:path";
import { here, home, assets } from "./paths.mjs";

const html = await readFile(join(here, "index.html"), "utf8");
const roots = { engine: join(home, "engine"), fonts: join(assets, "fonts"), ui: join(home, "public") };
const bootstrap = await readFile(join(roots.engine, "bootstrap.js"), "utf8");
const mime = {
  ".js": "text/javascript",
  ".css": "text/css",
  ".woff2": "font/woff2",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};
const port = Number(process.env.PORT || 8091);

createServer(async (req, res) => {
  res.setHeader("Cache-Control", "no-store");
  res.setHeader("Permissions-Policy", "unload=(self)");
  try {
    const url = new URL(req.url, "http://localhost");
    if (url.pathname === "/") {
      const mode = url.searchParams.get("backend") === "original" ? "original" : "flow";
      res.setHeader("Content-Type", "text/html; charset=utf-8");
      return res.end(
        html
          .replaceAll("{{mode}}", mode)
          .replace("<!--engine-->", () => (mode === "flow" ? "<script>" + bootstrap + "</script>" : "")),
      );
    }
    const [, root, ...parts] = decodeURIComponent(url.pathname).split("/");
    if (!Object.hasOwn(roots, root)) throw Error();
    const file = resolve(roots[root], ...parts);
    if (!file.startsWith(roots[root] + sep) || !(await stat(file)).isFile()) throw Error();
    res.setHeader("Content-Type", mime[extname(file)] || "application/octet-stream");
    const hashed = /-[a-f0-9]{16}(_bg)?\.(js|wasm)$|-[A-Z0-9]{8}\.(js|css|woff2)$/.test(file);
    if (hashed) res.setHeader("Cache-Control", "public, max-age=31536000, immutable");
    const wasm = extname(file) === ".wasm";
    if (wasm) res.setHeader("Vary", "Accept-Encoding");
    const br = wasm && /\bbr\b/.test(req.headers["accept-encoding"] || "");
    if (br) res.setHeader("Content-Encoding", "br");
    createReadStream(br ? file + ".br" : file)
      .on("error", () => res.destroy())
      .pipe(res);
  } catch {
    res.writeHead(404).end();
  }
}).listen(port, "127.0.0.1", () => console.log("http://127.0.0.1:" + port + "/"));
