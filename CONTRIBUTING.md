# Contributing to fsx

Thanks for taking the time. Bug reports with a reproduction are the most useful contribution; pull requests are
welcome for anything in the open issues or the roadmap below.

## Before you start

- For anything larger than a bug fix, open an issue first and describe the change. It saves both of us a rewrite.
- Keep changes small and focused. One pull request, one purpose.
- fsx favours few dependencies and a small binary. A new dependency needs a reason in the pull request.

## Build and test

```sh
cargo build
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

CI runs the same four commands on Windows, Linux and macOS, plus a build on the minimum supported Rust version
(1.89). Tests that touch environment variables (`FSX_HOME`, `FSX_VAULT`, `FSX_DENY`) hold `store::ENV_LOCK`; new
tests that set them must do the same.

## Rules for changes

- New logic with a branch, loop, parser or a security decision comes with a test.
- Benchmarks and performance claims need the command, the machine and the raw numbers. Numbers in docs come from
  [docs/BENCHMARKS.md](docs/BENCHMARKS.md) and nowhere else.
- Never commit real paths, indexes, vault notes or anything from your own disk. Test fixtures are generated in temp
  folders.
- JSON output is an interface: if you rename or remove a field, say so in the pull request and in `CHANGELOG.md`.
- Commit messages: imperative mood, one line under 72 characters, details in the body.

## Roadmap

- Incremental updates from file-system events, with a periodic reconciliation walk.
- `plan-dedup`: a reviewable plan of which duplicates to remove, never automatic deletion.
- Linux and macOS benchmarks.
- Optional elevated fast path on NTFS (MFT and USN journal).

## Licensing

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined
in the Apache-2.0 license, shall be dual licensed under MIT OR Apache-2.0, without any additional terms or conditions.

By participating you agree to the [Code of Conduct](CODE_OF_CONDUCT.md).
