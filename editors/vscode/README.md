# confq for VS Code

Marks mistakes in YAML files while you type, and values that programs read differently, such as `no` and `3.10`. It offers the repair, and
completes the keys of Kubernetes, Kustomize, Compose, GitHub, GitLab and Helm.

This extension only starts the program [confq](https://confq.dev), which does all the work on your computer and never goes online. So
[install confq](https://confq.dev/docs/installation/) first. [What you see and what you can choose](https://confq.dev/docs/editors/) is
the same as in other editors.

## Settings

| Setting | What it is |
|---|---|
| `confq.path` | the program, if VS Code does not find it. `which confq`, or `where confq` on Windows, prints the whole path. A project cannot set it |
| `confq.ignore` | rules to leave out, such as `["boolean-word"]` |
| `confq.languages` | the languages of VS Code that confq looks at. `json`, `jsonc` and `toml` are off at first |

`confq: Restart` in the command palette starts the program again, for example after an update.

## Build it

The extension is in no marketplace yet. This builds the file `dist/confq.vsix` with Node.js 22.18 or newer, and installs it:

<!-- not run: needs Node.js and loads its packages -->
```sh
npm ci --ignore-scripts
npm run package
code --install-extension dist/confq.vsix
```

`npm test` needs the program of this repository, so run `cargo build` before it. `npm run test:editor` loads VS Code once and tries the
extension in it, on Linux without a screen with `xvfb-run -a` in front.
