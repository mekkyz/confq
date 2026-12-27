// Puts the extension and the library that it uses into one file, together with the licences of that library.

import { copyFileSync, existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { build } from "esbuild";

const { metafile } = await build({
  entryPoints: ["src/extension.ts"],
  outfile: "dist/extension.cjs",
  bundle: true,
  platform: "node",
  format: "cjs",
  target: "node20",
  external: ["vscode"],
  minify: true,
  metafile: true,
});

const folder = /^(.*node_modules\/(?:@[^/]+\/)?[^/]+)\//;
const packages = new Set(Object.keys(metafile.inputs).flatMap((file) => folder.exec(file)?.[1] ?? []));
// a library can have others inside of its own files, so everything that one of them names counts too
for (const place of packages) {
  const { dependencies = {} } = JSON.parse(readFileSync(`${place}/package.json`, "utf8"));
  for (const name of Object.keys(dependencies)) {
    const own = `${place}/node_modules/${name}`;
    packages.add(existsSync(own) ? own : `node_modules/${name}`);
  }
}
const texts = [...packages].sort().map((place) => {
  const { name, version, license } = JSON.parse(readFileSync(`${place}/package.json`, "utf8"));
  const file = readdirSync(place).find((entry) => /^licen[cs]e/i.test(entry));
  if (file === undefined) {
    throw new Error(`${name} has no text of its licence`);
  }
  return `${name} ${version} (${license})\n\n${readFileSync(`${place}/${file}`, "utf8").trim()}\n`;
});
writeFileSync("dist/THIRD-PARTY-LICENSES", texts.join(`\n${"-".repeat(80)}\n\n`));
copyFileSync("../../LICENSE", "LICENSE");
