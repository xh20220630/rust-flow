import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { join } from "node:path";

export const here = fileURLToPath(new URL(".", import.meta.url));
export const home = process.env.FLOW_WHITEBOARD_HOME || here;
export const dependency = createRequire(join(home, "package.json"));
export const assets = join(home, "node_modules/@excalidraw/excalidraw/dist/prod");
