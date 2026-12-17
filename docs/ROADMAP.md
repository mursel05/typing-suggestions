# Roadmap

Ordered by priority. Each item ships on its own and is tested on Windows before the next starts.

## Done

- **MVP**: n-gram model that learns from your typing, ghost text after the caret, Tab to accept, Esc to dismiss, tray menu, privacy gate (password fields, blocked apps, numbers never learned).
- **Phase 2**: real text before the caret via UI Automation, so suggestions work after clicking into existing text; UIA caret fallback.
- **Smoothness**: no key delay (measured ~3 ms median with and without the app), caret lookup on its own thread, ghost text slides with typing, no flicker.
- **Learn words immediately** instead of only on Enter, click or app switch.
- **English base dictionary** (30k words) and word pairs from Tatoeba: common words complete from day one, using the previous word; personal words win as you type more.
- **Stricter short prefixes**: nothing after 1 letter, a higher bar after 2-3 letters (on sample emails: 67% of shown suggestions right, up from 55%).
- **Per-app on/off from the tray**: "Disable in <app>" / "Enable in <app>" for the last app you typed in, saved to `blocked_apps`.
- **Start with Windows**: tray toggle that adds or removes a per-user Run-key entry.
- **Azerbaijani base dictionary**: 30k words from LocalDoc/azerbaijani_words_frequency (MIT), mixed with English by the language of recent words. On sample Azerbaijani messages 20% of positions show a suggestion and 58% of those are right; English accuracy is unchanged (66% vs 67%). Azerbaijani word pairs are a follow-up.
- **More than one candidate**: Ctrl+Space cycles through up to 3 word completions, and mid-word with no ghost text it asks for the best guess (swallowed only when there is something to show, so the app's own Ctrl+Space still works otherwise); Tab accepts the one shown.
- **Typo correction**: when the typed prefix (4+ letters) matches no known word, one edit (swap, missing, extra or wrong letter) is tried and a clear winner is shown as `→ word`; Tab erases the typed word and types the fix. Capitalized words mid-sentence are left alone (likely names), and corrected words can be at most 3 letters longer than what was typed. No false corrections on the sample texts.
- **Forget, reset, export**: Shift+Esc on visible ghost text removes that word and its word pairs from the model and adds it to `never_suggest`; tray "Export learned words" writes a word/count list and opens it in Explorer; "Reset learned words..." asks first and keeps a backup of the model.
- **Encrypted model**: `model.bin` is sealed with Windows DPAPI (current user) and an existing plain model is encrypted on first start; `encrypt_model = false` turns it off. Exports are plain text on purpose.
- **Sentence-aware casing**: after `.`, `!` or `?` the model offers a likely sentence opener (when at least 50% sure) with a capital letter, and typo fixes there are capitalized; Azerbaijani words get `İ`, not `I`. The language mix now looks at the last 12 words across sentences.
- **Settings window**: tray "Settings..." opens a window with the main switches (suggestions, learning, dictionaries and languages, typo fixes, encryption, start with Windows) and usage stats (shown, accepted, characters saved, words learned, kept in `stats.toml`); "Edit config file" for everything else.
- **Tiny next-word model (phone-keyboard style)**: a 3.4 MB word LSTM trained on 2.1M Tatoeba English sentences, bundled in the exe and run in pure Rust (about 2.5 ms per new word, cached while you type the word). It is blended into the dictionary prior for English and predicts the next word after a space when it is at least 50% sure. On the sample emails: shown suggestions right 80% (was 67%), right word at 27% of letters (was 20%), next word after a space right 64% of the time it is offered. Validation perplexity 75.6, top-1 24%.
- **Azerbaijani next-word model**: the same 3.5 MB LSTM design trained on 1.5M sentences from Azerbaijani Wikipedia (dump of 2026-12-01, CC BY-SA 4.0) plus Tatoeba's Azerbaijani sentences. Each language's model is used only while that language dominates the recent words, so English context never borrows Azerbaijani guesses. On the sample Azerbaijani messages the right word now shows at 17% of letters (was 13%) with about the same accuracy of shown suggestions (47% vs 49%); English is unchanged. On 200 held-out Wikipedia paragraphs (55,809 letters) the right word shows at 22% of letters (was 13%) and shown suggestions are right 47% of the time (was 41%). Validation perplexity 465, top-1 16.5%: weaker than English because a 20k-word vocabulary covers only 75% of Azerbaijani word forms.
- **Release builds**: pushing a `v*` tag that matches the workspace version builds, tests and attaches a zip (exe, README, data credits, SHA-256) to a draft GitHub Release.
- **Emails, links and versions as words**: symbols between letters or digits (`. @ / \ : + # ~`, plus the existing `' - _`) no longer split a word, and a leading `@` or `#` is kept, so `you@example.com`, `github.com/user/repo`, `@handle` and `v0.2.0` are learned, suggested and forgotten whole. A `.` inside such a word no longer ends a sentence. Tokens with a run of 6+ digits (cards, IBANs, phone numbers, codes) are never learned.
- **`tsg` command and installer**: `tsg add/train/forget/stats/settings/start`; `add` makes words suggestable at once without typing them twice. While the app runs, commands are handed to it (WM_COPYDATA), so nothing it holds in memory overwrites them. A per-user Inno Setup installer adds a Start menu entry, optional start with Windows and PATH entry, and an uninstall entry that asks whether to delete learned data. Starting the app a second time opens the running app's settings.

## Next

1. **Azerbaijani subword model**: split words into stem and suffix pieces so the model covers more Azerbaijani word forms than the 75% a word vocabulary reaches.
2. **Code signing** so SmartScreen doesn't warn.
