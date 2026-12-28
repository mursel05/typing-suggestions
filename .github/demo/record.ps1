$ErrorActionPreference = 'Stop'
$version = 'v0.6.2'
$work = Join-Path $env:RUNNER_TEMP 'demo'
$out = Join-Path $env:GITHUB_WORKSPACE 'demo-capture'
New-Item -ItemType Directory -Force $work, $out, "$env:APPDATA\typing-suggestions" | Out-Null

gh release download $version --repo $env:GITHUB_REPOSITORY --pattern '*windows-x64.zip' --dir $work
Expand-Archive (Get-ChildItem "$work\*.zip").FullName -DestinationPath "$work\app"
$app = (Get-ChildItem "$work\app" -Recurse -Filter typing-suggestions.exe | Select-Object -First 1).FullName
Set-Content "$env:APPDATA\typing-suggestions\config.toml" 'check_for_updates = false'

$notepadKey = 'HKCU:\Software\Microsoft\Notepad'
New-Item -Path $notepadKey -Force | Out-Null
Set-ItemProperty $notepadKey lfFaceName 'Segoe UI'
Set-ItemProperty $notepadKey iPointSize 180 -Type DWord
Set-ItemProperty $notepadKey fWrap 1 -Type DWord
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
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, StringBuilder l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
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
    public static string TextOf(IntPtr h) { var s = new StringBuilder(8192); SendMessage(h, 0x000D, (IntPtr)8192, s); return s.ToString(); }
}
'@
[Native]::SetProcessDPIAware() | Out-Null
(New-Object -ComObject Shell.Application).MinimizeAll()

Start-Process $app -ArgumentList '--background'
Start-Sleep 4
$notepad = Start-Process notepad.exe -PassThru
Start-Sleep 4
$notepad.Refresh()
$window = $notepad.MainWindowHandle
[Native]::SetWindowPos($window, [IntPtr](-1), 0, 0, 960, 400, 0x40) | Out-Null
[Native]::SetForegroundWindow($window) | Out-Null
Start-Sleep 1
[Native]::Children($window) | ForEach-Object { Write-Host "child $([Native]::ClassOf($_))" }
[Native]::Click(480, 250)
Start-Sleep 2
[Native]::SetCursorPos(1000, 700) | Out-Null

$start = [Diagnostics.ProcessStartInfo]::new('ffmpeg')
$start.Arguments = "-hide_banner -y -f gdigrab -draw_mouse 0 -framerate 20 -offset_x 0 -offset_y 0 -video_size 960x400 -i desktop -c:v libx264 -preset veryfast -crf 16 -pix_fmt yuv420p `"$out\capture.mp4`""
$start.UseShellExecute = $false
$start.RedirectStandardInput = $true
$start.RedirectStandardError = $true
$ffmpeg = [Diagnostics.Process]::Start($start)
$ffmpegLog = $ffmpeg.StandardError.ReadToEndAsync()
Start-Sleep 2

$events = [Collections.Generic.List[string]]::new()
function Mark($key) { $events.Add("$([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) $key") }
function Type-Text($text) {
    foreach ($c in $text.ToCharArray()) { [Native]::Char($c); Start-Sleep -Milliseconds 75 }
}
function Wait-Ghost($label) {
    $deadline = (Get-Date).AddSeconds(8)
    while ((Get-Date) -lt $deadline) {
        $overlay = [Native]::FindWindow('TypingSuggestionsOverlay', $null)
        if ($overlay -ne [IntPtr]::Zero -and [Native]::IsWindowVisible($overlay)) { Write-Host "ghost shown: $label"; return }
        Start-Sleep -Milliseconds 40
    }
    Write-Host "NO GHOST: $label"
    $script:missing++
}
function Accept-All($label) {
    Wait-Ghost $label
    Start-Sleep -Milliseconds 800
    Mark 'Tab'
    [Native]::Tap(0x09)
    Start-Sleep -Milliseconds 450
}
function Accept-Word($label) {
    Wait-Ghost $label
    Start-Sleep -Milliseconds 1000
    Mark 'Ctrl+Right'
    [Native]::Key(0x11, $true, $false)
    [Native]::Key(0x27, $true, $true)
    [Native]::Key(0x27, $false, $true)
    [Native]::Key(0x11, $false, $false)
    Start-Sleep -Milliseconds 450
}
$script:missing = 0

Type-Text 'Thank '; Accept-All 'you'
Type-Text ' '; Accept-All 'for'
Type-Text ' your em'; Accept-All 'ail'
Type-Text '. I am looking forw'; Accept-Word 'ard to'; Accept-All 'to'
Type-Text ' see'; Accept-All 'ing'
Type-Text ' you ne'; Accept-All 'xt'
Type-Text ' we'; Accept-All 'ek'
Type-Text '.'; [Native]::Tap(0x0D); Start-Sleep -Milliseconds 300
Type-Text 'Please let '; Accept-All 'me'
Type-Text ' kn'; Accept-All 'ow'
Type-Text ' if you have any qu'; Accept-All 'estions'
Type-Text '.'; [Native]::Tap(0x0D); Start-Sleep -Milliseconds 300
Type-Text 'I will definately'; Accept-All 'definitely (fix)'
Type-Text ' be there.'
Start-Sleep 2

$ffmpeg.StandardInput.Write('q')
if (-not $ffmpeg.WaitForExit(20000)) { $ffmpeg.Kill() }
$log = $ffmpegLog.Result
Set-Content "$out\ffmpeg.log" $log
$events | Set-Content "$out\events.txt"

$edit = [Native]::Children($window) | Where-Object { [Native]::ClassOf($_) -match '^(Edit|RichEdit)' } | Select-Object -First 1
$text = [Native]::TextOf($edit)
Set-Content "$out\text.txt" $text
Write-Host "TEXT:`n$text"
Write-Host "missing suggestions: $script:missing"
Get-Content "$env:LOCALAPPDATA\typing-suggestions\typing-suggestions.log" -ErrorAction SilentlyContinue
Stop-Process -Id $notepad.Id -Force
