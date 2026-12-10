# FSX Isoline install (for agents and people)

FSX Isoline installs one binary, `fsx`. Goal: `fsx` on the `PATH`, the MCP server registered, one root indexed. Every step can be re-run safely.

## 1. Get the binary

Pick one.

**Release archive.** From <https://github.com/L2-ootm/fsx-isoline/releases/latest> download the archive for the platform:

| Platform | Archive |
|---|---|
| Windows x64 | `fsx-isoline-<version>-x86_64-pc-windows-msvc.zip` |
| Linux x64 | `fsx-isoline-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| macOS Apple silicon | `fsx-isoline-<version>-aarch64-apple-darwin.tar.gz` |

Verify it before extracting:

```powershell
# Windows
(Get-FileHash .\fsx-isoline-0.1.1-x86_64-pc-windows-msvc.zip -Algorithm SHA256).Hash.ToLower()
Select-String fsx-isoline-0.1.1-x86_64-pc-windows-msvc.zip SHA256SUMS.txt
```

```sh
# Linux / macOS
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
```

Put the binary in a folder on the `PATH` (for example `~/.local/bin`, or `%USERPROFILE%\.local\bin` on Windows).

**Cargo.** `cargo install fsx-isoline` (needs Rust 1.89 or newer; builds SQLite from source, so a C compiler must be
present: MSVC Build Tools on Windows, `cc` elsewhere).

Check: `fsx --version` prints `fsx 0.1.1`.

## 2. Register the MCP server

Claude Code:

```sh
claude mcp add fsx --scope user -- fsx mcp
claude mcp list          # fsx should show as connected
```

Other clients: add this to the client's `mcpServers` config (locations in [docs/MCP.md](docs/MCP.md)):

```json
{ "mcpServers": { "fsx": { "command": "fsx", "args": ["mcp"] } } }
```

On Windows, a running `fsx mcp` locks `fsx.exe`. Close the clients that use it before replacing the binary.

## 3. Index something

```sh
fsx scan D:\          # or ~ or /data
fsx status
fsx du D:\ --top 10
```

The first scan of a large system drive takes seconds to tens of seconds; later queries take milliseconds. If the
result says `cut_dirs > 0`, some very slow subtrees were skipped and listed; use `--mode exact` when you need
every file.

## 4. Optional

- Hide more folders from results: set `FSX_DENY=.aws;private`.
- Memory vault: `fsx mem add --type fact --title "..."`; it lives in `~/.fsx/vault` (or `FSX_VAULT`).
- Semantic recall: `fsx mem model pull` downloads the model once (512 MB `model.safetensors` plus two small JSON
  files); it is the only network use in fsx.
- Teach an agent the rules: copy [SKILL.md](SKILL.md) into the agent's skills folder
  (for Claude Code: `~/.claude/skills/fsx/SKILL.md`).

## Uninstall

Remove the binary, run `claude mcp remove fsx` (or delete the `mcpServers` entry), and delete the data folder
(`%LOCALAPPDATA%\fsx` or `~/.local/share/fsx`) and, if you want, the vault (`~/.fsx`).
