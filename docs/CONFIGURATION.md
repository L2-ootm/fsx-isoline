# Configuration

fsx has no config file for the index; it reads three environment variables.

| Variable | Default | Meaning |
|---|---|---|
| `FSX_HOME` | Windows: `%LOCALAPPDATA%\fsx`. Elsewhere: `$XDG_DATA_HOME/fsx`, else `~/.local/share/fsx` | Data folder: one `<root>.db` index per scanned root, `mem.sqlite`, `models/`. |
| `FSX_VAULT` | `~/.fsx/vault` | Memory vault folder. |
| `FSX_DENY` | (empty) | Extra folder names hidden from results, semicolon separated, case-insensitive. Example: `.aws;private;node_modules`. |

Always hidden: `.ssh`, `.gnupg`, `.fsx`. Hidden folders still count in folder totals; `find` reports how many
matches were hidden in `hidden_by_deny_list`.

The memory vault has its own settings file, `<vault>/_design/mem.toml`, described in [MEMORY.md](MEMORY.md).

## Index files

- One SQLite database per scanned root, named after the root (`d.db` for `D:\`, `c__windows.db` for `C:\Windows`).
- A scan writes a new database next to the old one and renames it into place, so readers never see a half-written
  index. Full hashes of files whose path, size and modification time did not change are carried over.
- Per directory the index stores its listing time and status (`complete`, `cut`, `stalled`, `skipped`), so totals
  can say when they are partial.

Delete the data folder to remove every index. fsx recreates it on the next scan.
