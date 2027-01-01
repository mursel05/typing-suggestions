# Agent guide

Typing Suggestions shows inline ghost text after the caret in any Windows app and inserts it on Tab. Rust workspace, offline by design.

Read next, as needed:

- [README.md](README.md): features, keys, `tsg` commands, config keys, updates.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): threads, Tab race handling, caret lookup, overlay, prediction.
- [tools/nwp/README.md](tools/nwp/README.md): next-word model training and file formats.
- [crates/predictor/data/README.md](crates/predictor/data/README.md): data sources and licenses.

This repository is public. Do not commit roadmaps or plans (`docs/ROADMAP.md` is gitignored and stays untracked), personal details, device names or conversation logs.

## Layout

| Path | Platform | Contents |
| --- | --- | --- |
| `crates/predictor` | any | Tokenizer, personal n-gram model, dictionaries, language packs, neural next-word inference |
| `crates/engine` | any | `Session` (typed text and learning policy), config, paths, language pack files, update/version logic, stats |
| `crates/app` | Windows | Package `typing-suggestions`: hooks, focus, caret, overlay, injection, tray, settings, IPC, updater, CLI, and the `tsg` wrapper (`src/bin/tsg.rs`) |
| `installer/` | Windows | Inno Setup script |
| `site/` | any | Website and promo video ([site/README.md](site/README.md)); `site/engine` builds `engine` for WebAssembly, outside the workspace |
| `tools/nwp/` | any | PyTorch training, evaluation and data preparation |
| `tools/icon/` | any | Regenerates `assets/icon` |

Put logic in `predictor` or `engine` whenever it does not need Win32, so it can be unit tested on any OS. `predictor` and `engine` must not depend on Windows.

## Build, test, lint

Rust 1.88+ (edition 2024). CI (`.github/workflows/ci.yml`, `windows-latest`) runs these on every pull request:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p typing-suggestions
```

A separate CI job runs `cargo audit --deny warnings`.

On Linux or macOS the tests cover `predictor` and `engine` only, and the app crate compiles to a stub. Type-check and lint the Windows code with:

```bash
rustup target add x86_64-pc-windows-msvc
cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
```

This does not link or run anything. Windows behavior (hooks, overlay, UI Automation, installer) is only verified by CI tests and by running the app on Windows, so say what you could not test.

Tools:

```bash
cargo run --release -p engine --example typing_bench
cargo run --release -p predictor --example probe -- 0.45 --file <lines.txt> --phrase <probability>
cargo run --release -p predictor --example next_words -- <model.bin> "some context"
cargo run --release -p predictor --example nwp_latency -- <model.bin> --text <eval.txt, more than 50 sentences>
```

## Testing on a real machine

Typing while the app runs teaches the personal model. Before a smoke test, exit the app and copy `%LOCALAPPDATA%\typing-suggestions\model.bin` aside; afterwards exit the app and put it back. `tsg forget <word>` also removes test words, but it adds them to `never_suggest`, so do not use it on real words.

## Privacy rules

These are product guarantees. Keep them true.

- All network code lives in `crates/app/src/win/updater.rs`. It only sends plain `GET` requests to GitHub hosts and never references typing data.
- Only the controller and the CLI call the updater.
- `crates/engine/tests/privacy_guard.rs` enforces the two rules above and rejects networking crates. Do not weaken it to make a change pass.
- Nothing is suggested or learned in detected password fields, read-only fields or `blocked_apps`. Any failed UI Automation focus check (timeout, error, service unavailable) must keep suspending input until a retry succeeds.
- Text typed after anything that can move focus is held and learned only after the focused field has been checked (`needs_field_check` / `confirm_field` in `crates/engine/src/session.rs`). If the check fails or focus moves first, it is dropped.
- Words without letters are never learned. Plain words with more than 2 digits, and compound tokens (emails, links, versions, paths) with 6 or more digits in a row, are never learned (`is_learnable` in `crates/predictor/src/model.rs`).
- Text read from the document through UI Automation is context only and is never learned.
- The learned model is encrypted with DPAPI by default.

## Language packs

No language-specific code. Anything that differs between languages (words, casing, typo alphabet, next-word model) lives in data files.

- English is compiled in: `en_30k.txt`, `en_bigrams.txt`, `en_nwp.bin`, `en_rules.txt` in `crates/predictor/data/`.
- Other languages are downloaded on demand. They are listed in `data/languages.txt` as `<code> <Name>`, with files in `data/<code>/`: `words.txt` (required), `bigrams.txt`, `nwp.bin`, `rules.txt` (optional).
- `rules.txt` lines: `alphabet <letters>`, `uppercase <lower> <upper>`, `lowercase <upper> <lower>`.
- The release workflow publishes each file as `lang-<code>-<file>` and lists it in `SHA256SUMS.txt`.
- The app downloads from the release that matches its own version, so a build whose version has no published release with these assets cannot download them.
- Adding a language: add the folder and the catalog line, and document the data source and license in `crates/predictor/data/README.md` and `THIRD_PARTY_NOTICES.md`.

## Next-word model

Training is PyTorch (`tools/nwp`), export is a custom binary format with int8 embeddings, and inference is hand-written Rust in `crates/predictor/src/neural.rs`. `TSNWP1` is the word model and `TSNWP2` the stem and suffix model.

Any change to the format or the math must be made in both the training scripts and `neural.rs`. Check that both give the same next words with the `next_words` example, and check size and per-key latency. `tools/nwp/run_size_compare.ps1` trains and compares hidden sizes on an NVIDIA GPU.

## Releases and auto-update

1. Bump `version` in the workspace `Cargo.toml` (this updates `Cargo.lock` on the next build) and the version in the README commands.
2. Push a tag `v<version>`. `.github/workflows/release.yml` fails if it does not match the package version, then creates a draft release.
3. A maintainer publishes the draft.

Releases are signed through SignPath only when the repository variable `SIGNPATH_ORGANIZATION_ID` is set; otherwise the workflow builds them unsigned. Each signed release needs two approvals in SignPath (binaries, then installer). The artifact configurations in `.signpath/artifact-configurations/` are copies of the ones set up in SignPath and enforce the product name and version, so keep `crates/app/app.rc` and the installer's version info in step with them.

Do not tag or publish without the maintainer's approval: installed apps update from published releases. Keep the asset names `typing-suggestions-v<version>-setup.exe` and `SHA256SUMS.txt`, because the updater in shipped versions depends on them (`crates/engine/src/update.rs`).

## Code conventions

- Do not add code comments. Make names and structure explain the code.
- Keep changes focused on the task and follow the existing module boundaries.
- Add a crate only when it gives real value. Never add one that can open network connections.
- Keep the low-level hook callback free of COM, UI Automation and cross-process calls (see ARCHITECTURE.md).
- Add tests for behavior changes. Update README and docs when behavior changes.

## Pull requests

Work on a branch and open a pull request against `main`. CI must pass. Leave merging to the maintainer unless asked.
