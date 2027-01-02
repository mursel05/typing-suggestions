# Architecture

Typing Suggestions shows inline ghost text after the caret in any Windows app and inserts it when you press Tab. Everything runs locally; nothing leaves the machine.

## Crates

| Crate | Platform | Responsibility |
| --- | --- | --- |
| `predictor` | any | Tokenizer, n-gram model (unigram/bigram/trigram with interpolation), word completion, next-word and phrase prediction, persistence (postcard). |
| `engine` | any | `Session`: the text typed since the last caret jump, learning policy, suspension for sensitive fields, and settings (`config.toml`, blocklist). |
| `typing-suggestions` (`crates/app`) | Windows | Keyboard/mouse hooks, focus tracking, caret lookup, ghost-text overlay, text injection, tray menu, CLI (`add`, `train`, `forget`, `stats`, `settings`; handed to the running app over WM_COPYDATA when it is up) and the `tsg` console wrapper. |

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

Each queued input increments a sequence number. When the controller shows a suggestion it records the sequence it was computed for. The hook swallows Tab (and Ctrl+Right, which accepts one word) only if that recorded sequence equals the current one, so a Tab pressed after more keystrokes (before the overlay caught up) passes through to the app untouched.

## Text context

Keystrokes build the `Session` buffer as you type. Any caret jump (mouse click, arrows, Home/End, shortcuts, focus change, Tab without a suggestion) commits the typed text to the model and marks the context unknown.

On the next refresh the controller reads up to 400 characters before the caret through UI Automation (`TextPattern2::GetCaretRange`, or the first `TextPattern` selection) and seeds the session with it. Seeded text is context only: it is never learned, so existing documents don't skew the model. Only text you actually type after it is learned, with the seeded words as its n-gram context. If the document hasn't caught up with keys already typed, they are appended to the seed. Controls without a text pattern fall back to keystrokes alone.

Our own `SendInput` events carry a marker in `dwExtraInfo` and are ignored by the hook (accepted text is appended to the buffer directly). Other injected input, such as on-screen keyboards or automation tools, is treated like typing, including `VK_PACKET` Unicode input.

## Caret position

1. `GetGUIThreadInfo` system caret (Win32 edits, Notepad, many classic apps).
2. MSAA `OBJID_CARET` via `AccessibleObjectFromWindow` (Chromium/Electron, Office).
3. UI Automation caret range bounding box; when the collapsed range has no box, the right edge of the previous character (or left edge of the next one at a line start).

If no caret is found the suggestion is not shown.

Some apps, such as WhatsApp, are a web page shown by WebView2 inside the app's own window. When the page is drawn into that window (the WinUI 3 way), the window with the keyboard focus is a `Chrome_WidgetWin_0` that belongs to the app, has no caret, and hides the page: UI Automation reports a plain pane as the focused element. `Automation::focused_element` then searches the web view for the element that has the keyboard focus and uses it for everything: the password and read-only check, the text context, the caret and the text after it. The search walks the page (about 240 ms on a test page with 2,000 message rows), so the element is kept and only looked up again when it loses the focus. If nothing in the page has the focus yet, the check counts as failed and typing stays suspended until it succeeds.

Nothing is shown when text follows the caret on the same line (`some|times`, `some| other words`), because the ghost text would be drawn over it. The check reads up to 64 characters after the caret through UI Automation and looks for anything visible before the next line break. That text is only tested, never stored or learned. Controls without a text pattern cannot be checked and still show suggestions.

While a suggestion is on screen the caret is looked up again 50 ms after each answer, because scrolling, resizing and layout changes move the text without any key press. `CaretFollower` in `engine` decides what to do: a shift along the line moves the ghost text with the caret; a bigger move hides it (Tab then goes to the app) until two lookups in a row agree, and then it is drawn at the new place. A caret that has moved is ignored while UI Automation reports the focused field offscreen or the caret outside the field, so nothing is drawn over a toolbar when the field is scrolled away.

## Overlay

While you type along the ghost text (the new suggestion is the tail of the one on screen), the overlay stays up and is redrawn at the new caret instead of hiding and reappearing, so it doesn't flicker. It is shifted right immediately by the measured width of the typed characters, then snapped to the real caret once the lookup returns. It is never accepted until it has been redrawn for the latest keystroke.

Caret lookups run on their own thread because Chromium answers MSAA/UIA calls slowly (100+ ms) while it is handling input. Requests are coalesced, so a slow app delays the ghost text by one lookup at most and never builds a backlog or blocks keystroke handling.

A layered, click-through, no-activate, topmost popup. Text is drawn white-on-black into a 32-bit DIB with grayscale antialiasing, and the luminance becomes per-pixel alpha tinted with the configured color, so the ghost text has no background box. Font size follows caret height. The first glyph starts 1 px right of the caret's left edge, where the app would draw the next character, so there is no gap between the typed text and the ghost text.

## Latency

The hook thread runs at time-critical priority and the process opts out of Windows power throttling (efficiency mode), which otherwise delays low-level hook callbacks and stalls typing system-wide. Every 30 s the log reports keyboard-hook callback time and input delivery delay; controller steps over 25 ms are logged as `slow ...`.

## Privacy

- Typing is suspended (nothing queued, nothing learned) when the focused control is a password field (UI Automation `IsPassword`, or a Win32 `ES_PASSWORD` edit) or the foreground process is on `blocked_apps`.
- A focus check that fails for any reason (timeout, error, UI Automation unavailable) counts as a password field. It is retried every 0.5 s, or every 2 s after a timeout.
- Windows reports focus changes with a delay, so keys can arrive before the check. After a caret jump, Enter or a focus event the field is unconfirmed: what is typed there stays in memory and is not learned. The refresh that follows the first typing pause checks the field, then learns the held words. If the field is off limits, or Enter or another jump comes first, the held text is dropped.
- Exporting learned words writes plain text, so Settings warns first and the user picks the file.
- Defaults block password managers, terminals, IDEs with their own completion, and remote-desktop clients (Tab has meaning there).
- Words without letters are never learned. Plain words with more than two digits, and compound tokens (emails, links, versions, paths) with six or more digits in a row, are never learned.
- `learn = false` keeps suggesting from the existing model without updating it.
- The model lives at `%LOCALAPPDATA%\typing-suggestions\model.bin`, encrypted with DPAPI for the current Windows user, and never leaves the machine.
- The only network code is in `crates/app/src/win/updater.rs`: the update check and the language downloads (WinHTTP, GET only, no cookies, redirects followed only to GitHub hosts, every downloaded file verified against `SHA256SUMS.txt`). `crates/engine/tests/privacy_guard.rs` fails CI if network APIs appear anywhere else or if the updater references typing data.

## Prediction

- Base dictionary: a built-in English frequency list (30k words). It acts as a Dirichlet prior on the personal unigram: P(w) = (c(w) + 20000 * P_dict(w)) / (N + 20000), where c(w) is how often you typed w and N is all words you typed. Only English is compiled in. Other languages are listed in `crates/predictor/data/languages.txt`; their files live in `data/<code>/` (`words.txt`, optional `bigrams.txt`, `nwp.bin` and `rules.txt`), are published as `lang-<code>-<file>` release assets and are downloaded on demand. With several languages, P_dict is a mix of each language's probability, weighted by how many of the last 12 words appear only in that language's list (squared, then normalized), so English text ranks English words and Azerbaijani text ranks Azerbaijani words. Case folding maps the dotted capital İ to i. A language's `rules.txt` lists the letters tried when fixing a typo and any letter cases that differ from the Unicode default (Azerbaijani pairs i with İ and ı with I), so adding a language needs no code. A word you typed a few times can't outrank a common word yet; words you use a lot take over as you type more. Dictionary words need no minimum count; personal-only words still need `min_word_count`.

- Completion: candidates come from trigram/bigram successors plus a prefix range scan of the vocabulary; scored by interpolated probability (0.6 trigram, 0.3 bigram, 0.1 unigram). A suggestion is shown only when the best word was seen at least `min_word_count` times and holds at least `min_confidence` of the candidate mass; with 2-3 letters typed the bar is `short_prefix_confidence` (0.45), and after a single letter 0.35 (`first_letter_confidence` in `PredictorConfig`).
- Next word: after a space, from your bigram/trigram successors when one was seen at least 3 times with probability at least 0.4, otherwise from the next-word model when its top word has probability at least 0.37. When the typed text is already a whole word, the predictor also weighs starting the next word: the word's share of the candidate mass (how likely it is finished) times the next word's probability must clear the same bars and beat the best completion's share. Then the next word is shown with its leading space (`thank` → ` you`), and Ctrl+Right inserts the space and that word.
- Phrase: after the completed or predicted word, greedily append up to `max_phrase_words`. Each extra word comes from your n-grams when one has probability at least 0.55 (seen at least 3 times), otherwise from the built-in next-word model of the current language when its top word has probability at least 0.65. On held-out conversational English, about 72% of the extra words shown were the words actually typed next. Tab inserts the whole phrase; Ctrl+Right inserts the next word plus a space and keeps the rest on screen.
- Azerbaijani words take long chains of endings, so the Azerbaijani next-word model predicts a stem (18,000) and then its ending (about 1,600) instead of a whole word. Each word is split once into the best-scoring stem plus at most one compound ending (`danış` + `malıyam`), so the LSTM still takes one step per word and the file stays about 3.6 MB. This covers 90% of held-out Wikipedia words instead of 77%, and 94% of everyday Tatoeba sentences. While you type a word, the model also proposes stem + ending forms that are missing from the 30k dictionary, which then compete with the dictionary's words. Numbers keep their endings as context (`1918-ci` → `ildə`). Endings are only computed for stems with probability at least 1e-5; rarer stems use the ending's average share. After a single typed letter every candidate uses the average share, so scoring a few thousand candidates stays cheap and does not fill the cached distributions.
- The next-word model keeps its last 8 distributions (keyed by context), so the sentence prior and each phrase step are computed once per context, not on every keystroke. A distribution costs a few milliseconds on a laptop CPU.
- Casing follows the most frequent mid-sentence form; an all-caps prefix gives an all-caps suggestion.
