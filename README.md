# Typing Suggestions

Copilot-style inline word and phrase suggestions in every Windows app. Type, see gray ghost text after the caret, press **Tab** to accept or **Esc** to dismiss. Fully offline: a personal n-gram model learns from what you type and never leaves your machine.

## Build

Requires Rust 1.88+ and Windows 10 1607 or later.

```powershell
cargo build --release
.\target\release\typing-suggestions.exe
```

The app runs in the tray. Right-click the tray icon to pause, edit settings, reload settings or exit.

## Teach it your vocabulary

It starts empty and learns as you type. To bootstrap it from your own writing (notes, exported emails, docs):

```powershell
.\target\release\typing-suggestions.exe train notes.txt emails.txt
.\target\release\typing-suggestions.exe stats
```

## Settings

`%APPDATA%\typing-suggestions\config.toml` is created on first run:

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `true` | Master switch |
| `learn` | `true` | Update the model from typing |
| `blocked_apps` | password managers, terminals, IDEs, RDP | Executables where it stays off |
| `max_phrase_words` | `3` | Extra words appended after a completion |
| `min_confidence` | `0.3` | How sure the model must be before showing a completion |
| `min_word_count` | `2` | Times a word must be seen before it is suggested |
| `max_model_ngrams` | `2000000` | Rare n-grams are pruned above this size |
| `overlay.font_family` / `color` / `opacity` / `font_scale` | `Segoe UI`, `#8c8c8c`, `230`, `0.8` | Ghost text look |

The model is stored at `%LOCALAPPDATA%\typing-suggestions\model.bin`, the log next to it.

## Development

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

`predictor` and `engine` are platform independent and tested on any OS. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
