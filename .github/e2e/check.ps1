$ErrorActionPreference = 'Stop'
$app = (Resolve-Path 'target\release\typing-suggestions.exe').Path
$page = (Resolve-Path '.github\e2e\page.html').Path
New-Item -ItemType Directory -Force "$env:APPDATA\typing-suggestions" | Out-Null
Set-Content "$env:APPDATA\typing-suggestions\config.toml" 'check_for_updates = false'

$notepadKey = 'HKCU:\Software\Microsoft\Notepad'
New-Item -Path $notepadKey -Force | Out-Null
Set-ItemProperty $notepadKey fWrap 0 -Type DWord
Set-ItemProperty $notepadKey StatusBar 0 -Type DWord

Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class Native {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, EnumProc f, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, StringBuilder l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr e);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern short VkKeyScan(char c);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);

    public static void Key(byte vk, bool down, bool extended) {
        uint flags = (down ? 0u : 2u) | (extended ? 1u : 0u);
        keybd_event(vk, (byte)MapVirtualKey(vk, 0), flags, UIntPtr.Zero);
    }
    public static void Tap(byte vk) { Key(vk, true, false); Key(vk, false, false); }
    public static void TapExtended(byte vk) { Key(vk, true, true); Key(vk, false, true); }
    public static void Char(char c) {
        short scan = VkKeyScan(c);
        bool shift = (scan & 0x100) != 0;
        if (shift) Key(0x10, true, false);
        Tap((byte)(scan & 0xff));
        if (shift) Key(0x10, false, false);
    }
    public static void Click(int x, int y) {
        SetCursorPos(x, y);
        mouse_event(2, 0, 0, 0, UIntPtr.Zero);
        mouse_event(4, 0, 0, 0, UIntPtr.Zero);
    }
    public static List<IntPtr> Children(IntPtr parent) {
        var found = new List<IntPtr>();
        EnumChildWindows(parent, (h, l) => { found.Add(h); return true; }, IntPtr.Zero);
        return found;
    }
    public static string ClassOf(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    public static string TitleOf(IntPtr h) { var s = new StringBuilder(2048); GetWindowText(h, s, 2048); return s.ToString(); }
    public static string TextOf(IntPtr h) { var s = new StringBuilder(8192); SendMessage(h, 0x000D, (IntPtr)8192, s); return s.ToString(); }
}
'@
[Native]::SetProcessDPIAware() | Out-Null
(New-Object -ComObject Shell.Application).MinimizeAll()

$script:failed = 0
$script:lines = [Collections.Generic.List[string]]::new()
function Report($name, $ok, $detail) {
    if ($ok) { $status = 'PASS' } else { $status = 'FAIL'; $script:failed++ }
    $line = "$status $name :: $detail"
    $script:lines.Add($line)
    Write-Host $line
}
function Show($value) { ($value -replace "`t", '\t') }
function Type-Text($text) {
    foreach ($c in $text.ToCharArray()) { [Native]::Char($c); Start-Sleep -Milliseconds 75 }
}
function Ghost-Visible {
    $overlay = [Native]::FindWindow('TypingSuggestionsOverlay', $null)
    return ($overlay -ne [IntPtr]::Zero -and [Native]::IsWindowVisible($overlay))
}
function Wait-Ghost($seconds) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($watch.Elapsed.TotalSeconds -lt $seconds) {
        if (Ghost-Visible) { return [int]$watch.ElapsedMilliseconds }
        Start-Sleep -Milliseconds 20
    }
    return -1
}
function Ghost-Stays-Hidden($seconds) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($watch.Elapsed.TotalSeconds -lt $seconds) {
        if (Ghost-Visible) { return $false }
        Start-Sleep -Milliseconds 20
    }
    return $true
}
function Press-Tab { [Native]::Tap(0x09); Start-Sleep -Milliseconds 600 }
function Press-Enter { [Native]::Tap(0x0D); Start-Sleep -Milliseconds 400 }
function Press-CtrlRight {
    [Native]::Key(0x11, $true, $false)
    [Native]::TapExtended(0x27)
    [Native]::Key(0x11, $false, $false)
    Start-Sleep -Milliseconds 600
}
function Foreground { [Native]::TitleOf([Native]::GetForegroundWindow()) }

Start-Process $app -ArgumentList '--background'
Start-Sleep 5

$notepad = Start-Process notepad.exe -PassThru
Start-Sleep 4
$notepad.Refresh()
$window = $notepad.MainWindowHandle
[Native]::SetWindowPos($window, [IntPtr](-1), 0, 0, 1000, 450, 0x40) | Out-Null
[Native]::SetForegroundWindow($window) | Out-Null
Start-Sleep 1
[Native]::Click(500, 250)
Start-Sleep 3
Write-Host "foreground: $(Foreground)"
$edit = [Native]::Children($window) | Where-Object { [Native]::ClassOf($_) -match '^(Edit|RichEdit)' } | Select-Object -First 1
Write-Host "notepad text control: $([Native]::ClassOf($edit))"
function Notepad-Line { ([Native]::TextOf($edit) -split "`r?`n")[-1] }

function Notepad-Accept($name, $typed, $expected, [switch]$ByWord) {
    try {
        Type-Text $typed
        $shownAfter = Wait-Ghost 8
        Start-Sleep -Milliseconds 700
        if ($ByWord) { Press-CtrlRight } else { Press-Tab }
        $line = Notepad-Line
        Report $name (($shownAfter -ge 0) -and ($line -ceq $expected)) "typed '$typed', ghost after $shownAfter ms, line now '$(Show $line)', expected '$expected'"
    } catch { Report $name $false "error $_" }
    Type-Text '.'
    Press-Enter
}

Notepad-Accept 'notepad: completion after one letter' 'Can you h' 'Can you help me'
Notepad-Accept 'notepad: next word before the space, Tab' 'thank' 'thank you'
Notepad-Accept 'notepad: next word before the space, Ctrl+Right' 'on the other' 'on the other hand' -ByWord
Notepad-Accept 'notepad: next word after a space (0.37 bar)' 'Happy new ' 'Happy new year'

try {
    Type-Text 'words after'
    Start-Sleep -Milliseconds 800
    [Native]::TapExtended(0x24)
    Start-Sleep -Milliseconds 600
    Type-Text 'th'
    $hidden = Ghost-Stays-Hidden 2
    Press-Tab
    $line = Notepad-Line
    Report 'notepad: nothing when text follows the caret' ($hidden -and ($line -ceq "th`twords after")) "ghost stayed hidden: $hidden, line now '$(Show $line)', expected 'th\twords after'"
} catch { Report 'notepad: nothing when text follows the caret' $false "error $_" }
[Native]::TapExtended(0x23)
Press-Enter
Write-Host "notepad text:`n$([Native]::TextOf($edit))"
Stop-Process -Id $notepad.Id -Force
Start-Sleep 1

$edge = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe", "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
$edgeProfile = Join-Path $env:RUNNER_TEMP 'edge-profile'
$url = ([Uri]$page).AbsoluteUri
Start-Process $edge -ArgumentList "--app=$url", "--user-data-dir=$edgeProfile", '--no-first-run', '--no-default-browser-check', '--disable-sync', '--window-position=0,0', '--window-size=1000,450'
$browser = [IntPtr]::Zero
$deadline = (Get-Date).AddSeconds(30)
while ((Get-Date) -lt $deadline -and $browser -eq [IntPtr]::Zero) {
    Start-Sleep -Milliseconds 500
    $found = Get-Process msedge -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -like '*"focus"*' } | Select-Object -First 1
    if ($found) { $browser = $found.MainWindowHandle }
}
Write-Host "edge window: $browser title $([Native]::TitleOf($browser))"
[Native]::SetForegroundWindow($browser) | Out-Null
Start-Sleep 2
Write-Host "foreground: $(Foreground)"
function Page {
    $title = [Native]::TitleOf($browser)
    $start = $title.IndexOf('{'); $end = $title.LastIndexOf('}')
    if ($start -lt 0 -or $end -lt $start) { return $null }
    return $title.Substring($start, $end - $start + 1) | ConvertFrom-Json
}
function Focus-Field($key) { [Native]::Tap($key); Start-Sleep -Milliseconds 300; [Native]::TapExtended(0x23); Start-Sleep 3 }

function Browser-Accept($name, $typed, $expected) {
    try {
        Focus-Field 0x73
        Type-Text $typed
        $shownAfter = Wait-Ghost 8
        Start-Sleep -Milliseconds 700
        Press-Tab
        Start-Sleep -Milliseconds 300
        $state = Page
        Report $name (($shownAfter -ge 0) -and ($state.t -ceq $expected) -and ($state.focus -eq 't')) "typed '$typed', ghost after $shownAfter ms, field now '$($state.t)' with focus on '$($state.focus)', expected '$expected' and focus on 't'"
    } catch { Report $name $false "error $_" }
}

Browser-Accept 'edge: next word before the space, Tab' 'thank' 'thank you'
Browser-Accept 'edge: completion after one letter' 'Can you h' 'Can you help me'

try {
    Focus-Field 0x71
    Type-Text 'thank'
    $hidden = Ghost-Stays-Hidden 2
    Press-Tab
    Start-Sleep -Milliseconds 300
    $state = Page
    Report 'edge: nothing in a password field' ($hidden -and ($state.p -eq 5) -and ($state.focus -eq 'n')) "ghost stayed hidden: $hidden, password length $($state.p) (expected 5), focus moved to '$($state.focus)' (expected 'n')"
} catch { Report 'edge: nothing in a password field' $false "error $_" }

Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force
$log = Join-Path $env:LOCALAPPDATA 'typing-suggestions\typing-suggestions.log'
if (Test-Path $log) { Write-Host "app log:"; Get-Content $log -Tail 40 | ForEach-Object { Write-Host "  $_" } }

foreach ($line in $script:lines) {
    $message = $line -replace '%', '%25' -replace "`r", '' -replace "`n", '%0A'
    if ($line.StartsWith('PASS')) { Write-Host "::notice title=e2e::$message" } else { Write-Host "::error title=e2e::$message" }
}
Write-Host "$($script:lines.Count - $script:failed) of $($script:lines.Count) checks passed"
if ($script:failed -gt 0) { exit 1 }
