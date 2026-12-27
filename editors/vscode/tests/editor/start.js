// Runs suite.cjs in a real VS Code, which this loads once into .vscode-test. On Linux without a screen: xvfb-run npm run test:editor

import { mkdtempSync, cpSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { runTests } from "@vscode/test-electron";
import { program } from "../program.js";

const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const work = mkdtempSync(join(tmpdir(), "confq-"));
try {
  const project = join(work, "project");
  cpSync(here("project"), project, { recursive: true });
  // the one setting that a project cannot make
  mkdirSync(join(work, "user", "User"), { recursive: true });
  writeFileSync(join(work, "user", "User", "settings.json"), JSON.stringify({ "confq.path": program }));
  await runTests({
    version: process.env.VSCODE ?? "stable",
    extensionDevelopmentPath: here("../.."),
    extensionTestsPath: here("suite.cjs"),
    launchArgs: [project, "--user-data-dir", join(work, "user"), "--disable-extensions", "--disable-workspace-trust", "--disable-gpu"],
  });
} finally {
  rmSync(work, { recursive: true, force: true });
}
