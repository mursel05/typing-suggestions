# Typing Suggestions

Copilot-style inline word and phrase suggestions in every Windows app. Type, see gray ghost text after the caret, press **Tab** to accept, **Ctrl+Space** to see the next of up to 3 candidates (or to ask for one mid-word when none is shown), **Esc** to dismiss, or **Shift+Esc** to forget the suggested word for good. Fully offline: a personal n-gram model learns from what you type and never leaves your machine.

## Install

Download the zip from [Releases](https://github.com/mursel05/typing-suggestions/releases), extract it and run `typing-suggestions.exe`. The exe is not code-signed yet, so SmartScreen may warn on first run.

## Build

Requires Rust 1.88+ and Windows 10 1607 or later.

```powershell
cargo build --release
.\target\release\typing-suggestions.exe
```

The app runs in the tray. Right-click the tray icon to pause, turn suggestions off or on for the app you were just using, start with Windows, export or reset what it has learned, open settings (switches and usage stats), reload settings or exit.

To cut a release, bump `version` in the workspace `Cargo.toml`, then push a matching tag (`git tag v0.2.0 && git push origin v0.2.0`). CI builds, tests and attaches the zip to a draft release that you publish from GitHub.

## Teach it your vocabulary

Common English and Azerbaijani words complete out of the box from built-in 30k-word dictionaries, and a small built-in neural next-word model (like a phone keyboard's) ranks English words by the whole sentence so far; the language of the words you just typed decides which list weighs more. Your own words and phrases are learned as you type and take priority. To bootstrap it from your own writing (notes, exported emails, docs), or to drop learned words you don't want (exit the app from the tray first):

```powershell
.\target\release\typing-suggestions.exe train notes.txt emails.txt
.\target\release\typing-suggestions.exe forget teh wrongword
.\target\release\typing-suggestions.exe stats
```

## Settings

`%APPDATA%\typing-suggestions\config.toml` is created on first run:

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `true` | Master switch |
| `learn` | `true` | Update the model from typing |
| `base_dictionary` | `true` | Complete common words before the model has learned them |
| `typo_correction` | `true` | Offer the corrected word (shown as `→ word`) when what you typed matches no known word; Tab replaces it |
| `never_suggest` | `[]` | Words never to suggest (Shift+Esc adds to this) |
| `encrypt_model` | `true` | Encrypt the learned model with Windows DPAPI (readable only by your Windows account) |
| `next_word_model` | `true` | Use the built-in English next-word model |
| `languages` | `["en", "az"]` | Base dictionaries to use |
| `blocked_apps` | password managers, terminals, IDEs, RDP | Executables where it stays off |
| `max_phrase_words` | `3` | Extra words appended after a completion |
| `min_confidence` | `0.25` | How sure the model must be before showing a completion |
| `short_prefix_confidence` | `0.45` | Stricter bar when only 2-3 letters are typed (nothing is suggested after 1 letter) |
| `min_word_count` | `2` | Times a word must be seen before it is suggested |
| `max_model_ngrams` | `2000000` | Rare n-grams are pruned above this size |
| `overlay.font_family` / `color` / `opacity` / `font_scale` | `Segoe UI`, `#8c8c8c`, `230`, `0.8` | Ghost text look |

The model is stored at `%LOCALAPPDATA%\typing-suggestions\model.bin` (encrypted with DPAPI), the log next to it.

## Development

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

`predictor` and `engine` are platform independent and tested on any OS. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/ROADMAP.md](docs/ROADMAP.md).

## Data

The English base dictionary is derived from [FrequencyWords](https://github.com/hermitdave/FrequencyWords) (CC BY-SA 4.0) and the Azerbaijani one from [LocalDoc/azerbaijani_words_frequency](https://huggingface.co/datasets/LocalDoc/azerbaijani_words_frequency) (MIT); see [crates/predictor/data/README.md](crates/predictor/data/README.md).
