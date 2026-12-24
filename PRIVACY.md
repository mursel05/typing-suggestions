# Privacy policy

Typing Suggestions does not collect, send or sell personal data. There are no accounts, analytics, telemetry or crash reports.

## What stays on your computer

What the app learns from your typing, its settings, usage counts and log are kept in your Windows profile under `%LOCALAPPDATA%\typing-suggestions` and `%APPDATA%\typing-suggestions`. The learned model is encrypted with Windows DPAPI by default. Nothing is learned in detected password fields or in blocked apps. **Export learned words** in Settings writes an unencrypted text file where you choose to save it, only when you ask for it. You can reset what was learned in Settings, and the uninstaller offers to delete everything except files you exported to another folder.

## Network requests

The app only downloads files from this project's releases on GitHub. It never uploads anything, and no request contains anything you typed.

| Request | When | How to turn it off |
| --- | --- | --- |
| Check for a new release | Once a day, and when you press **Check for updates now** | Untick **Automatic updates** in Settings, and do not press the button |
| Download an update | When you choose **Install update** or run `tsg update` | Do not choose it |
| Download language files | When you turn on a language other than English | Keep only English |

As with any download, GitHub receives your IP address and a user agent naming the app. GitHub's handling of them is covered by the [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

## Contact

Open an issue at https://github.com/mursel05/typing-suggestions/issues.
