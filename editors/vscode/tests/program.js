// The program for the tests. CONFQ names another one than the one that cargo has built.

import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

const name = process.platform === "win32" ? "confq.exe" : "confq";
export const program = process.env.CONFQ ?? fileURLToPath(new URL(`../../../target/debug/${name}`, import.meta.url));
if (!existsSync(program)) {
  throw new Error(`${program} is missing, so run "cargo build" first`);
}
