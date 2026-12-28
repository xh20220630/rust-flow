import { copyFileSync } from "node:fs";

copyFileSync(new URL("../crates/flow-design/LICENSE-APACHE", import.meta.url), "LICENSE-APACHE");
