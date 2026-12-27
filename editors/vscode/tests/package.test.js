// What package.json promises, and what the program knows.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { program } from "./program.js";

const file = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));

test("the extension starts for each language that can be chosen", () => {
  const { items, default: usual } = file.contributes.configuration.properties["confq.languages"];
  assert.deepEqual(items.enum.map((language) => `onLanguage:${language}`), file.activationEvents);
  assert.ok(usual.every((language) => items.enum.includes(language)));
});

test("a project cannot choose the program", () => {
  assert.equal(file.contributes.configuration.properties["confq.path"].scope, "machine");
});

test("nobody publishes the extension by mistake", () => {
  assert.equal(file.private, true);
});

test("the program takes rules of lint and of validate, as the settings say", () => {
  const messages = [
    { id: 1, method: "initialize", params: { capabilities: {} } },
    { id: 2, method: "shutdown" },
    { method: "exit" },
  ].map((message) => JSON.stringify({ jsonrpc: "2.0", ...message }));
  const input = messages.map((message) => `Content-Length: ${message.length}\r\n\r\n${message}`).join("");
  execFileSync(program, ["lsp", "--ignore", "boolean-word,unknown-key"], { input, stdio: ["pipe", "ignore", "ignore"] });
});
