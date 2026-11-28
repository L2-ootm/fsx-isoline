# Security policy

## Supported versions

Only the latest release receives security fixes while fsx is before 1.0.

## Reporting a vulnerability

Report privately through GitHub: **Security > Report a vulnerability**
(<https://github.com/L2-ootm/fsx-isoline/security/advisories/new>). Do not open a public issue for a vulnerability.

Include the version (`fsx --version`), the platform, and steps to reproduce. You will get an answer within seven
days. Once a fix is released, the advisory is published with credit to the reporter unless you ask otherwise.

## What fsx does and does not do

Knowing the trust model helps judge what counts as a vulnerability.

- **Local only.** fsx reads directory metadata and, for `dups`, file contents. It opens no ports. The only network
  access is `fsx mem model pull`, which downloads three files from huggingface.co over HTTPS with `curl`, at a pinned
  commit for the default model, and only when you run it.
- **Writes only its own files.** The index databases and model files in the data folder (`FSX_HOME`), and notes in
  the vault (`FSX_VAULT`). It never modifies, moves or deletes your files.
- **The index is sensitive.** It holds the path of every file it scanned. Anyone who can read your data folder can
  read those paths. Keep the data folder out of synced or shared folders.
- **MCP results contain real paths.** An agent connected over MCP receives them. The server instructions ask agents
  not to send them to third parties, but that is a request to the model, not an enforcement.
- **Deny list.** `.ssh`, `.gnupg`, `.fsx` and `FSX_DENY` folders are hidden from result lists. They are still walked
  and counted in totals; the deny list is a display filter, not an access control.
- **Vault input checks.** `fsx mem add` refuses e-mail addresses, phone numbers and token-like strings, and note ids
  are validated so they cannot leave the vault (`..`, absolute paths, drive letters).

In scope: a way to make fsx write outside its data folder or vault, read through a path the vault rules refuse,
execute code, or leak index contents over the network. Out of scope: an agent misusing results it was given.
