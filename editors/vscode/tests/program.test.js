// Where the program is found, without an editor.

import assert from "node:assert/strict";
import { test } from "node:test";
import { findProgram, serverCommand } from "../src/program.ts";

const computer = (platform, environment, files) => ({
  platform,
  environment,
  isFile: (path) => files.includes(path),
});

test("a name is looked for in the folders of PATH, and where install.sh puts it", () => {
  const environment = { HOME: "/home/ada", PATH: "/usr/bin:.:/opt/bin" };
  const find = (name, ...files) => findProgram(name, computer("linux", environment, files));
  assert.equal(find("confq", "/opt/bin/confq", "/usr/bin/confq"), "/usr/bin/confq");
  assert.equal(find("confq", "/home/ada/.local/bin/confq"), "/home/ada/.local/bin/confq");
  assert.equal(find("confq"), undefined);
  assert.equal(findProgram("confq", computer("linux", {}, ["/usr/bin/confq"])), undefined);
});

test("a whole path is taken as it is, and one in the project is not", () => {
  const environment = { HOME: "/home/ada", PATH: "/usr/bin" };
  const find = (name) => findProgram(name, computer("linux", environment, ["/x/confq", "/home/ada/confq", "bin/confq", "./confq"]));
  assert.equal(find("/x/confq"), "/x/confq");
  assert.equal(find("~/confq"), "/home/ada/confq");
  assert.equal(find("/y/confq"), undefined);
  assert.equal(find("bin/confq"), undefined);
  assert.equal(find("./confq"), undefined);
});

test("on Windows, the program of npm is a .cmd file", () => {
  const environment = { USERPROFILE: "C:\\Users\\Ada", Path: "C:\\Windows;C:\\npm files" };
  const find = (name, ...files) => findProgram(name, computer("win32", environment, files));
  assert.equal(find("confq", "C:\\npm files\\confq", "C:\\npm files\\confq.cmd"), "C:\\npm files\\confq.cmd");
  assert.equal(find("confq", "C:\\npm files\\confq.exe", "C:\\npm files\\confq.cmd"), "C:\\npm files\\confq.exe");
  assert.equal(find("confq.exe", "C:\\Windows\\confq.exe"), "C:\\Windows\\confq.exe");
  assert.equal(find("D:\\tools\\confq", "D:\\tools\\confq.exe"), "D:\\tools\\confq.exe");
  assert.equal(find("tools\\confq", "tools\\confq.exe"), undefined);
});

test("only names of rules come into the command", () => {
  assert.deepEqual(serverCommand("/x/confq", []), { command: "/x/confq", args: ["lsp"], shell: false });
  assert.deepEqual(serverCommand("/x/confq", ["boolean-word", "a & calc", 1, "", "lost-zero"]).args, [
    "lsp",
    "--ignore",
    "boolean-word,lost-zero",
  ]);
  const { command, shell } = serverCommand("C:\\npm files\\confq.cmd", []);
  assert.deepEqual([command, shell], ['"C:\\npm files\\confq.cmd"', true]);
});
