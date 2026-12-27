// Starts `confq lsp` and passes its answers on to the editor. All that confq knows is in the program itself.

import { statSync } from "node:fs";
import { commands, env, type ExtensionContext, Uri, window, workspace } from "vscode";
import { LanguageClient } from "vscode-languageclient/node";
import { findProgram, serverCommand } from "./program.ts";

let client: LanguageClient | undefined;
/** The starts and stops run one after the other. */
let work: Promise<void> = Promise.resolve();

export async function activate(context: ExtensionContext): Promise<void> {
  context.subscriptions.push(
    commands.registerCommand("confq.restart", restart),
    workspace.onDidChangeConfiguration((change) => {
      if (change.affectsConfiguration("confq")) {
        void restart();
      }
    }),
  );
  await restart();
}

export async function deactivate(): Promise<void> {
  await next(stop);
}

function restart(): Promise<void> {
  return next(async () => {
    await stop();
    await start();
  });
}

function next(task: () => Promise<void>): Promise<void> {
  work = work.then(task).catch((error: unknown) => {
    void window.showErrorMessage(`confq: ${error instanceof Error ? error.message : String(error)}`);
  });
  return work;
}

async function stop(): Promise<void> {
  const old = client;
  client = undefined;
  // one that did not start or has crashed cannot stop
  await old?.dispose().catch(() => undefined);
}

async function start(): Promise<void> {
  const settings = workspace.getConfiguration("confq");
  const name = settings.get<string>("path", "confq").trim() || "confq";
  const program = findProgram(name, { platform: process.platform, environment: process.env, isFile });
  if (program === undefined) {
    void explainMissing(name);
    return;
  }
  const { command, args, shell } = serverCommand(program, settings.get<unknown[]>("ignore", []));
  const languages = settings.get<string[]>("languages", ["yaml"]);
  const documentSelector = languages.flatMap((language) => [
    { language, scheme: "file" },
    { language, scheme: "untitled" },
  ]);
  client = new LanguageClient("confq", "confq", { command, args, options: { shell } }, { documentSelector });
  await client.start();
}

function isFile(path: string): boolean {
  return statSync(path, { throwIfNoEntry: false })?.isFile() ?? false;
}

async function explainMissing(name: string): Promise<void> {
  const [install, settings] = ["How to install it", "Open the settings"];
  const message = `The program ${name} is not on this computer, or VS Code does not find it.`;
  const chosen = await window.showWarningMessage(message, install, settings);
  if (chosen === install) {
    await env.openExternal(Uri.parse("https://confq.dev/docs/installation/"));
  } else if (chosen === settings) {
    await commands.executeCommand("workbench.action.openSettings", "confq.path");
  }
}
