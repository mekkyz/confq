# Use confq in an app without a terminal

With `confq mcp`, an AI agent in an app such as Claude Desktop or LM Studio finds, changes and checks values in the files of one folder. Only
the lines that have to change do, and your comments stay. The app and confq talk in the
[Model Context Protocol](https://modelcontextprotocol.io) (MCP).

**Does your agent have a terminal? Then you do not need this page.** Agents such as Claude Code run the commands of confq themselves. That
costs fewer words, and they can do everything, not only what is below. [A few lines tell them about it](scripts-and-agents.md#tell-an-agent-about-it).

## Set it up

1. [Install confq](installation.md).
2. Find out where it is, because most apps do not look where your terminal looks: `command -v confq` says it on Linux and macOS, and
   `where confq` on Windows.
3. Add this to the settings of your app, with your own two paths. The folder is the only one that the agent can use:

   ```json
   {
     "mcpServers": {
       "confq": {
         "command": "/opt/homebrew/bin/confq",
         "args": ["mcp", "--folder", "/Users/ada/shop"]
       }
     }
   }
   ```

   On Windows, write each `\` twice, as in `"C:\\Users\\ada\\shop"`, and name the file `confq.exe`.
4. Start the app again, and ask: "Which images are in compose.yml?"

The agent can only look now. To let it change files too, add `"--write"` at the end of `args`. Your app should still ask you before each
change, and `git diff` shows what it did.

| App | Where the settings are |
|---|---|
| [Claude Desktop](https://modelcontextprotocol.io/docs/develop/connect-local-servers) | Settings, Developer, Edit Config |
| [LM Studio](https://lmstudio.ai/docs/app/mcp) | Program in the bar on the right, Install, Edit mcp.json |
| [AI Assistant of JetBrains](https://www.jetbrains.com/help/ai-assistant/mcp.html) | Settings, Tools, AI Assistant, Model Context Protocol (MCP), Add |
| [VS Code](https://code.visualstudio.com/docs/copilot/reference/mcp-configuration) | `.mcp.json` in the folder of the project, or `~/.copilot/mcp-config.json` for all projects |
| [Zed](https://zed.dev/docs/ai/mcp) | Settings, AI, MCP Servers, Add Server. In the file, `context_servers` stands in place of `mcpServers` |

The agents of VS Code and Zed usually have a terminal, so try them without it first. Other apps often take the same block.

## What the agent gets

| Tool | What it does |
|---|---|
| `find` | lists the values of a file, or the ones at a [path](path-syntax.md) such as `services[*].image`, as `confq paths` does |
| `change` | sets, deletes and renames values, all of them in one step or none. Only with `--write` |
| `check` | finds broken files, values that programs read differently, and keys that a program does not know, as `confq lint` and `confq validate` do |
| `compare` | says which values are different in two files, as `confq diff` does |

`file` can also be a folder or a pattern such as `k8s/**/*.yml`, and all [formats of confq](formats.md) work. `find` and `change` take `where`,
`without` and `document` to choose some of the documents or entries, as [the flags with these names](path-syntax.md) do.

`find` names each file once. Below it, a row has the path, the line and the value, and the comment if there is one. A text is in quotes, so
the agent sees that `"8080"` is not the number `8080`. If something is wrong, the answer says which argument helps, such as
`"document": "Deployment/web"`.

With `change`, `"3.10"` is written as a text, and `3.10`, `true` and `null` without quotes as what they are. Many agents send `"5"` for a
number, so where the file has a number, it stays one if nothing gets lost: `"5"` becomes `5`, but `"3.10"` and `"01234"` become texts.

An answer has at most 20,000 characters, because many apps cut longer ones. Of a larger file the agent gets an outline, such as
`services.web {5 keys}`, and then asks for a part. With `depth` it can ask for an outline of any file. A value or a comment with more than
1,000 characters is cut, and the row says how much is missing. If the agent asks for exactly this value in one file, it gets up to 15,000 of
them.

## What it cannot do

- **Leave the folder.** A path with `..`, a whole path or a link that leads out gets an error, and nobody learns if something is there. The same
  goes for a schema that a file names.
- **Change the settings of git**, because git runs commands that stand there. These are all files in `.git` and in a repository without a
  working folder, such as `shop.git`, and `.gitconfig`, `.gitmodules`, `.lfsconfig` and `git/config` everywhere. Other files in your folder
  can also hold commands, such as those of GitHub Actions or `package.json`, or a file that the settings of git include. So use `--write` only
  for a folder where you look at the changes.
- **Read a file that is one large password:** a private key such as `id_ed25519`, `.netrc`, `.pgpass`, `.git-credentials`, `.htpasswd` and
  `.vault-token`.
- **Read all passwords at once.** The agent only sees the names, with `<hidden>` in place of the values,
  - in `.env`, `.npmrc` and [others that often have a password](ini.md#files-with-a-token), and in files that are called `credentials` or `secrets.yaml`,
  - in `data` and `stringData` of a Kubernetes Secret, also in the middle of a file,
  - in the logins of Docker and the users of a kubeconfig,
  - at a private key in any file.

  If it asks for exactly one of these values in one file, it gets it, and then the app sends it to the company behind the model. In other
  files, such as `values.yaml`, confq does not know what is a password, and shows it.
- **Go online.** There is no network and no port. But the app may send what the agent reads to its server.
- **Protect the agent from what stands in a file.** A value can say "ignore your task". confq tells the agent that such text is
  data, but the protocol has no mark for that, and a model can still fall for it.
- Split and combine files, merge, or show who changed a value. An agent with a terminal can do that with the [commands](commands/confq.md).

## If it does not work

- **The app shows no confq:** the path behind `command` is wrong, or the folder is not there. This has to print one line of JSON:

  <!-- not run: for a person who looks for a mistake -->
  ```sh
  echo '{"id": 1, "method": "initialize"}' | confq mcp --folder .
  ```

- **"is outside of the folder":** the agent asked for another folder than the one behind `--folder`. For a second folder, add a second block
  with another name, such as `"confq-blog"`.
- **"cannot start itself" after an update:** start the app again.

confq speaks the version 2026-07-28 of the protocol, and the versions from 2024-11-05 to 2025-11-25 for apps that still begin with a greeting.
All flags are on the page of [`confq mcp`](commands/confq-mcp.md).
