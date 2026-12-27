// Finds the program and says how it is started. Nothing in here needs the editor, so the tests can use it alone.

import { posix, win32 } from "node:path";

/** What is known about the computer. */
export interface Computer {
  platform: string;
  environment: Record<string, string | undefined>;
  isFile: (path: string) => boolean;
}

/** How the language server is started. */
export interface Start {
  command: string;
  args: string[];
  /** A `.cmd` file, as npm writes it on Windows, only runs in a shell. */
  shell: boolean;
}

/** The whole path of a program, or nothing if it is not there. A name is looked for in the folders of `PATH`. */
export function findProgram(name: string, computer: Computer): string | undefined {
  const isWindows = computer.platform === "win32";
  const { join, isAbsolute } = isWindows ? win32 : posix;
  const endings = isWindows && !/\.(exe|cmd)$/i.test(name) ? [".exe", ".cmd"] : [""];
  const home = computer.environment[isWindows ? "USERPROFILE" : "HOME"];
  const wanted = home !== undefined && /^~[\\/]/.test(name) ? join(home, name.slice(2)) : name;
  if (/[\\/]/.test(wanted)) {
    // a relative path would mean a file of the project
    const isThere = (path: string) => isAbsolute(path) && computer.isFile(path);
    return endings.map((ending) => wanted + ending).find(isThere);
  }
  // on Windows, the variable is often called Path
  const key = Object.keys(computer.environment).find((key) => (isWindows ? key.toUpperCase() : key) === "PATH");
  const folders = (key === undefined ? "" : (computer.environment[key] ?? "")).split(isWindows ? ";" : ":");
  // install.sh and pipx use this folder, and a program from the dock of macOS does not know it
  const usual = home === undefined ? [] : [join(home, ".local", "bin")];
  const all = [...folders, ...usual].filter((folder) => isAbsolute(folder));
  return all.flatMap((folder) => endings.map((ending) => join(folder, wanted + ending))).find(computer.isFile);
}

/** The command for a program that was found. */
export function serverCommand(program: string, ignored: readonly unknown[]): Start {
  // the settings of a project can hold anything, and this can go through a shell
  const isRule = (name: unknown): name is string => typeof name === "string" && /^[a-z0-9-]+$/.test(name);
  const rules = ignored.filter(isRule);
  const args = rules.length > 0 ? ["lsp", "--ignore", rules.join(",")] : ["lsp"];
  const shell = /\.cmd$/i.test(program);
  return { command: shell ? `"${program}"` : program, args, shell };
}
