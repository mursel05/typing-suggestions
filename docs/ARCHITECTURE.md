# Architecture

Typing Suggestions shows inline ghost text after the caret in any Windows app and inserts it when you press Tab. Everything runs locally; nothing leaves the machine.

## Crates

| Crate | Platform | Responsibility |
| --- | --- | --- |
| `predictor` | any | Tokenizer, n-gram model (unigram/bigram/trigram with interpolation), word completion, next-word and phrase prediction, persistence (postcard). |
| `engine` | any | `Session`: the text typed since the last caret jump, learning policy, suspension for sensitive fields, and settings (`config.toml`, blocklist). |
| `typing-suggestions` (`crates/app`) | Windows | Keyboard/mouse hooks, focus tracking, caret lookup, ghost-text overlay, text injection, tray menu, CLI (`train`, `stats`). |

`predictor` and `engine` have no Windows dependencies, so all prediction and session logic is unit-tested on any OS.

## Threads

```
input-hooks thread                       controller (main) thread
------------------                       ------------------------
WH_KEYBOARD_LL / WH_MOUSE_LL             hidden controller window + message loop
  translate key -> engine::Input           WM_APP_INPUT: drain queue -> Session
  push to shared queue (seq += 1)  ---->   35 ms timer: caret lookup -> overlay
  Tab: swallow only if the visible         WinEvent focus/foreground -> privacy gate
       suggestion matches seq              SendInput accepted text
                                           tray menu, periodic model save
```

The hook callback never does COM, UI Automation or cross-process calls. Windows silently drops low-level hooks that are slow, and every millisecond spent there delays typing system-wide. All heavy work happens on the controller thread, which is COM MTA so UI Automation calls never pump messages re-entrantly.

### Tab acceptance without races

Each queued input increments a sequence number. When the controller shows a suggestion it records the sequence it was computed for. The hook swallows Tab only if that recorded sequence equals the current one, so a Tab pressed after more keystrokes (before the overlay caught up) passes through to the app untouched.

## Text context

The MVP rebuilds the text before the caret from the user's own keystrokes (`Session` buffer). Any caret jump (mouse click, arrows, Home/End, shortcuts, focus change, Tab without a suggestion) commits the buffer to the model and clears it. Our own `SendInput` events carry a marker in `dwExtraInfo` and are ignored by the hook (accepted text is appended to the buffer directly). Other injected input, such as on-screen keyboards or automation tools, is treated like typing.

Phase 2 replaces this with UI Automation `TextPattern` reads where the control supports it, so suggestions also work after clicking into existing text.

## Caret position

1. `GetGUIThreadInfo` system caret (Win32 edits, Notepad, many classic apps).
2. MSAA `OBJID_CARET` via `AccessibleObjectFromWindow` (Chromium/Electron, Office).
3. Phase 2: UI Automation `TextPattern2::GetCaretRange` for WinUI/UWP.

If no caret is found the suggestion is not shown.

## Overlay

A layered, click-through, no-activate, topmost popup. Text is drawn white-on-black into a 32-bit DIB with grayscale antialiasing, and the luminance becomes per-pixel alpha tinted with the configured color, so the ghost text has no background box. Font size follows caret height.

## Privacy

- Typing is suspended (nothing queued, nothing learned) when the focused control is a password field (UI Automation `IsPassword`, or a Win32 `ES_PASSWORD` edit) or the foreground process is on `blocked_apps`.
- Defaults block password managers, terminals, IDEs with their own completion, and remote-desktop clients (Tab has meaning there).
- Tokens with more than two digits (card numbers, codes, phone numbers) are never learned.
- `learn = false` keeps suggesting from the existing model without updating it.
- The model lives at `%LOCALAPPDATA%\typing-suggestions\model.bin` and never leaves the machine.

## Prediction

- Completion: candidates come from trigram/bigram successors plus a prefix range scan of the vocabulary; scored by interpolated probability (0.6 trigram, 0.3 bigram, 0.1 unigram). A suggestion is shown only when the best word was seen at least `min_word_count` times and holds at least `min_confidence` of the candidate mass.
- Next word: after a space, only from bigram/trigram successors seen at least 3 times with probability at least 0.4.
- Phrase: after the completed word, greedily append up to `max_phrase_words` while each next word has probability at least 0.55.
- Casing follows the most frequent mid-sentence form; an all-caps prefix gives an all-caps suggestion.

## Roadmap

1. MVP (this): n-gram layer, keystroke context, Win32 + MSAA caret, privacy gate, tray.
2. UI Automation text context and caret; per-app enable/disable from the tray; autostart.
3. Local LLM layer (llama.cpp via `llama-cpp-2`, or ONNX Runtime) for longer completions, ranked against the n-gram layer and run off the controller thread with cancellation.
4. Installer, signed binary, settings UI.
