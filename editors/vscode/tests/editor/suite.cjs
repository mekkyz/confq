// Runs inside of VS Code: are the findings there, and does an offer change the text?

const assert = require("node:assert/strict");
const { join } = require("node:path");
const vscode = require("vscode");

async function until(what, check) {
  for (let tries = 0; tries < 300; tries += 1) {
    const found = await check();
    if (found) {
      return found;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`nothing after 30 seconds: ${what}`);
}

/** VS Code stops a question if something in its window changes at the same time, such as while it starts. Then it is asked again. */
async function answer(what, ask) {
  const found = await until(what, async () => {
    try {
      return { answer: await ask() };
    } catch (error) {
      if (error?.name === "Canceled") {
        return undefined;
      }
      throw new Error(`${what}: ${error}`, { cause: error });
    }
  });
  return found.answer;
}

exports.run = async () => {
  const folder = vscode.workspace.workspaceFolders[0].uri.fsPath;
  const document = await vscode.workspace.openTextDocument(join(folder, "compose.yml"));
  const editor = await vscode.window.showTextDocument(document);
  const findings = () => vscode.languages.getDiagnostics(document.uri).filter(({ source }) => source === "confq");
  const rules = () => findings().map(({ code }) => (typeof code === "object" ? code.value : code)).sort();

  await until("both findings", () => findings().length === 2);
  assert.deepEqual(rules(), ["boolean-word", "unknown-key"]);

  const at = findings().find(({ message }) => message.includes("prots")).range;
  const offers = await answer("the offers for prots", () =>
    vscode.commands.executeCommand("vscode.executeCodeActionProvider", document.uri, at),
  );
  const offer = offers.find(({ title }) => title.includes("ports"));
  assert.ok(offer, `there is no offer for prots, only ${offers.map(({ title }) => title)}`);
  await vscode.workspace.applyEdit(offer.edit);
  assert.match(document.getText(), /^ {4}ports: \["80:80"\]$/m);
  await until("one finding less", () => findings().length === 1);

  // another setting starts the program again
  const settings = vscode.workspace.getConfiguration("confq");
  await settings.update("ignore", ["boolean-word"], vscode.ConfigurationTarget.Workspace);
  await until("no findings with the rule left out", () => findings().length === 0);
  await editor.edit((edit) => edit.insert(new vscode.Position(4, 0), "    memry: 1\n"));
  await until("a finding from the new server", () => findings().length === 1);
  assert.deepEqual(rules(), ["unknown-key"]);

  await settings.update("ignore", undefined, vscode.ConfigurationTarget.Workspace);
  await vscode.commands.executeCommand("confq.restart");
  await until("all findings after a restart", () => findings().length === 2);
  await vscode.commands.executeCommand("workbench.action.revertAndCloseActiveEditor");
};
