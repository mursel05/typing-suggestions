<p align="center"><img src="assets/icon/tsg.svg" width="96" height="96" alt="tsg logo"></p>

# Typing Suggestions

Copilot-style inline word and phrase suggestions in every Windows app.

Type, see gray ghost text after the caret, and press **Tab** to accept all of it. **Ctrl+Right** accepts just the next word of a multi-word phrase. **Ctrl+Space** shows the next of up to 3 candidates, or asks for one mid-word when none is shown. **Esc** dismisses the suggestion, and **Shift+Esc** forgets the suggested word for good.

Fully offline: a personal n-gram model learns from what you type and never leaves your machine.

![Typing in Notepad: gray suggestions appear after the caret, Tab accepts them, Ctrl+Right accepts one word, and a misspelled word is corrected](assets/demo.gif)

## Install

Download `typing-suggestions-vX.Y.Z-setup.exe` from [Releases](https://github.com/mursel05/typing-suggestions/releases) and run it. It installs for your Windows account only (no admin rights) into `%LOCALAPPDATA%\Programs\Typing Suggestions`, adds a **Typing Suggestions** Start menu entry, and optionally starts with Windows and puts the `tsg` command on your PATH. The installer and exe are not code-signed yet (see [Code signing policy](#code-signing-policy)), so SmartScreen may warn: choose "More info" > "Run anyway".

The app lives in the tray. Opening it from the Start menu while it is already running brings up its settings window instead of starting a second copy.

To uninstall, use **Settings > Apps > Installed apps > Typing Suggestions > Uninstall**. It stops the app, removes the start-with-Windows entry and `tsg` from PATH, and asks whether to also delete what it has learned and your settings (No keeps them for a reinstall).

A portable zip (`typing-suggestions.exe` and `tsg.exe`) is also attached to each release. To remove the portable version, turn off "Start with Windows" in Settings, exit from the tray, and delete the folder; your data is in the two folders listed under [Settings](#settings).

## Build

Requires Rust 1.88+ and Windows 10 1607 or later.

```powershell
cargo build --release
.\target\release\typing-suggestions.exe
```

Right-click the tray icon to pause, turn suggestions off or on for the app you were just using, open Settings or exit. Settings has four pages: **General** (suggestions, starting with Windows, automatic updates, typo corrections, the version with checking for and installing updates, opening the config file), **Languages**, **Privacy** (learning, exporting or resetting what it has learned) and **Statistics** (usage). **Reload settings** sits at the bottom of the sidebar on every page. Changes apply immediately, the window can be maximized, and the window follows the Windows light or dark theme. So does the tray menu on Windows 10 1903 or later.

**Export learned words** writes a plain text file (`word<TAB>count`) that anyone who can open it can read, unlike the encrypted model. The app warns about this and asks where to save it. Versions up to 0.4.0 saved exports as `learned-words-*.txt` in `%LOCALAPPDATA%\typing-suggestions`; delete those if you no longer need them.

To build the installer locally, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and run `ISCC /DAppVersion=0.6.3 installer\typing-suggestions.iss` after the release build; it writes `dist\typing-suggestions-v0.6.3-setup.exe`.

To cut a release, bump `version` in the workspace `Cargo.toml`, then push a matching tag (`git tag v0.6.3 && git push origin v0.6.3`). CI builds, tests and attaches the installer, the zip and `SHA256SUMS.txt` to a draft release that you publish from GitHub.

## Teach it your vocabulary

Common English words complete out of the box from a built-in 30k-word dictionary and a small neural next-word model (like a phone keyboard's) that ranks words by the whole sentence so far. Other languages (currently Azerbaijani) are optional downloads: turn one on under **Languages** in Settings. With several languages on, the language of the words you just typed decides which list weighs more. When the next words are very likely ("My na" → `me is`, "looking forw" → `ard to`), the ghost text continues into a short phrase. A completion can start after the first letter when one word is clearly the likeliest ("Can you h" → `elp me`), and once you have typed a whole word the next one can appear before you press space ("thank" → ` you`). Your own words and phrases are learned as you type and take priority.

Emails, links, @handles, file paths and versions are learned as one word, so after you type `you@example.com` twice it is suggested after a few letters like any other word, and Tab inserts all of it. Long digit runs (6 or more digits, such as card numbers, IBANs, phone numbers and one-time codes) are never learned.

The `tsg` command works whether or not the app is running; changes apply at once:

```powershell
tsg add you@example.com "best regards" @mursel05   # suggested right away; quote phrases
tsg train notes.txt emails.txt                      # learn from your own writing
tsg forget teh wrongword                            # remove and never suggest again
tsg stats                                           # model size and file locations
tsg settings                                        # open the settings window
tsg update                                          # install the newest release (--check only looks)
tsg help
```

`tsg` is installed next to `typing-suggestions.exe`; the portable zip has it too (`.\tsg.exe add ...`).

## Settings

`%APPDATA%\typing-suggestions\config.toml` is created on first run:

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `true` | Master switch |
| `learn` | `true` | Update the model from typing |
| `base_dictionary` | `true` | Complete common words before the model has learned them |
| `typo_correction` | `true` | Offer the corrected word (shown as `→ word`) when what you typed matches no known word; Tab replaces it |
| `never_suggest` | `[]` | Words never to suggest (Shift+Esc adds to this) |
| `encrypt_model` | `true` | Encrypt the learned model with Windows DPAPI (readable only by your Windows account); change it only in this file |
| `check_for_updates` | `true` | Look for a new release on GitHub once a day |
| `next_word_model` | `true` | Use the built-in English next-word model |
| `languages` | `["en"]` | Base dictionaries to use; a language other than `en` is downloaded from the release of your version |
| `blocked_apps` | password managers, terminals, IDEs, RDP | Executables where it stays off |
| `max_phrase_words` | `3` | Extra words appended after a completion or next word when the model is confident (`0` = single words only) |
| `min_confidence` | `0.25` | How sure the model must be before showing a completion |
| `short_prefix_confidence` | `0.45` | Bar when only 2-3 letters are typed (after 1 letter a built-in bar of 0.35 applies; neither goes below `min_confidence`) |
| `min_word_count` | `2` | Times a word must be seen before it is suggested |
| `max_model_ngrams` | `2000000` | Rare n-grams are pruned above this size |
| `overlay.font_family` / `color` / `opacity` / `font_scale` | `Segoe UI`, `#8c8c8c`, `230`, `0.8` | Ghost text look |

The model is stored at `%LOCALAPPDATA%\typing-suggestions\model.bin` (encrypted with DPAPI), the log and usage stats next to it.

## Updates

Once a day (first check a minute after start) the app asks GitHub which release is the latest. When a newer one exists, a tray notification appears and the tray menu shows **Install update**. Choosing it downloads the installer, checks it against the release's `SHA256SUMS.txt`, and runs it silently; the installer closes the app, keeps your settings, learned words and task choices, and starts it again. **Check for updates** under **General** in Settings checks on demand, and the same button then installs a newer version. A copy run from the portable zip only links to the release page.

What is sent: a plain HTTPS `GET` to `github.com` (and GitHub's download hosts for the installer), with the user agent `typing-suggestions/<version>`. No cookies, no typing data, no model, no settings. The network code lives in one file, `crates/app/src/win/updater.rs`, and a CI test fails if any other file uses network APIs or if that file references typing data. **Language files.** Turning on a language downloads its dictionary and next-word model from the release that matches your version, checks each file against `SHA256SUMS.txt`, and stores them in `%LOCALAPPDATA%\typing-suggestions\languages`. After an update they are refreshed automatically; if you upgrade from a version that had Azerbaijani built in, it is downloaded again on first start.

Turn automatic requests off with **Automatic updates** in Settings or `check_for_updates = false`.

The checksum guards against corrupted or swapped downloads, not against someone who controls the GitHub repository; the installer is not code-signed yet.

## Development

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

`cargo run --release -p engine --example typing_bench` measures load time, per-key latency and heap growth while typing English and Azerbaijani text; pass a key count for a longer run.

`predictor` and `engine` are platform independent and tested on any OS. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Data

The English base dictionary is derived from [FrequencyWords](https://github.com/hermitdave/FrequencyWords) (CC BY-SA 4.0) and the downloadable Azerbaijani one from [LocalDoc/azerbaijani_words_frequency](https://huggingface.co/datasets/LocalDoc/azerbaijani_words_frequency) (MIT); see [crates/predictor/data/README.md](crates/predictor/data/README.md).

## Code signing policy

Releases are not code-signed yet. Once the project is accepted by SignPath Foundation, release builds are signed as follows:

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

Signed files are built from this repository by the [release workflow](.github/workflows/release.yml) on GitHub-hosted runners, and every signing request is approved by hand.

| Role | Members |
| --- | --- |
| Authors and reviewers | [@mursel05](https://github.com/mursel05) |
| Approvers | [@mursel05](https://github.com/mursel05) |

Changes from anyone else are reviewed before they are merged.

Privacy: see the [privacy policy](PRIVACY.md).

## License

The code is released under the [MIT License](LICENSE). The bundled word lists and next-word models come from third-party sources under their own licenses (CC BY-SA 4.0, CC BY 2.0 FR, ODC-By 1.0 and MIT); see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
