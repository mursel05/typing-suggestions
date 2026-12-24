param(
    [string]$Work = "$env:USERPROFILE\tsg-train",
    [int[]]$Hidden = @(128, 256),
    [int]$Epochs = 2,
    [int]$FinewebSentences = 2500000,
    [double]$FoldFraction = 0.2,
    [int]$EvalLimit = 10000,
    [switch]$CheckOnly
)

$ErrorActionPreference = "Continue"
$Repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$Tools = "$Repo\tools\nwp"
$Data = "$Work\data"
$Runs = "$Work\runs"
New-Item -ItemType Directory -Force $Work, $Data, $Runs | Out-Null
$Log = "$Runs\progress.log"

function Step([string]$Text) {
    $line = "$(Get-Date -Format s) $Text"
    Write-Host $line -ForegroundColor Cyan
    Add-Content -Path $Log -Value $line
}

function Fail([string]$Text) {
    Step "FAILED: $Text"
    exit 1
}

function Download([string]$Url, [string]$Path) {
    if (Test-Path $Path) { return }
    Step "downloading $Url"
    & curl.exe -L --fail --retry 5 --retry-delay 15 -C - -o "$Path.part" $Url
    if ($LASTEXITCODE -ne 0) { Fail "download of $Url (rerun the script to resume)" }
    Move-Item -Force "$Path.part" $Path
}

function Run-Logged([string]$Name, [string[]]$Arguments) {
    Step "running $Name"
    & $Python -u @Arguments *>&1 | Tee-Object -FilePath "$Runs\$Name.log" -Append
    if ($LASTEXITCODE -ne 0) { Fail "$Name (see $Runs\$Name.log; rerun the script to resume)" }
}

function Test-Python([string]$Exe, [string[]]$Prefix) {
    try {
        $answer = & $Exe @Prefix -c "import sys; print(sys.version_info >= (3, 10))"
        return ($LASTEXITCODE -eq 0 -and "$answer".Trim() -eq "True")
    } catch {
        return $false
    }
}

Add-Type -Namespace Tsg -Name Power -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);'
[Tsg.Power]::SetThreadExecutionState([uint32]2147483649) | Out-Null

Step "work folder $Work, repo $Repo"
$battery = Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue
if ($battery -and $battery.BatteryStatus -ne 2) {
    Write-Warning "The laptop is on battery. Plug it in: training on battery is slow and the GPU may be throttled."
}

if (-not (Get-Command nvidia-smi -ErrorAction SilentlyContinue)) {
    Fail "nvidia-smi not found. Install the NVIDIA driver (NVIDIA App or nvidia.com/drivers) and rerun."
}
$smi = (& nvidia-smi) -join "`n"
if ($smi -notmatch "CUDA(?: UMD)? Version:\s*(\d+)\.(\d+)") { Fail "nvidia-smi did not report a CUDA version:`n$smi" }
$DriverCuda = [int]$Matches[1] * 10 + [int]$Matches[2]
$gpu = (& nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv,noheader) -join "; "
Step "GPU: $gpu, driver supports CUDA $($Matches[1]).$($Matches[2])"

$free = (Get-PSDrive -Name (Split-Path -Qualifier $Work).TrimEnd(":")).Free / 1GB
if ($free -lt 12) { Write-Warning ("Only {0:N0} GB free on the work drive; about 12 GB is needed." -f $free) }

$Python = "$Work\venv\Scripts\python.exe"
if (-not (Test-Path $Python)) {
    $baseExe = $null
    $basePrefix = @()
    if (Test-Python "py" @("-3")) { $baseExe = "py"; $basePrefix = @("-3") }
    elseif (Test-Python "python" @()) { $baseExe = "python" }
    if (-not $baseExe) {
        Step "installing Python 3.12 with winget"
        & winget install -e --id Python.Python.3.12 --scope user --silent --accept-package-agreements --accept-source-agreements
        $launcher = "$env:LOCALAPPDATA\Programs\Python\Launcher\py.exe"
        $direct = "$env:LOCALAPPDATA\Programs\Python\Python312\python.exe"
        if (Test-Python $launcher @("-3")) { $baseExe = $launcher; $basePrefix = @("-3") }
        elseif (Test-Python $direct @()) { $baseExe = $direct }
        else { Fail "Python 3.10+ is not available. Install it from python.org and rerun." }
    }
    Step "creating virtual environment"
    & $baseExe @basePrefix -m venv "$Work\venv"
    if ($LASTEXITCODE -ne 0) { Fail "python -m venv" }
    & $Python -m pip install --upgrade pip
}

$cudaReady = "$(& $Python -c "import torch; print(torch.cuda.is_available())")".Trim()
if ($cudaReady -ne "True") {
    $candidates = @(132, 130, 128, 126) | Where-Object { $_ -le $DriverCuda }
    if (-not $candidates) { Fail "The NVIDIA driver supports only CUDA $DriverCuda; update the driver to a version that supports CUDA 12.6 or newer and rerun." }
    foreach ($candidate in $candidates) {
        Step "installing PyTorch for CUDA $candidate"
        & $Python -m pip uninstall -y torch | Out-Null
        & $Python -m pip install torch --index-url "https://download.pytorch.org/whl/cu$candidate"
        if ($LASTEXITCODE -ne 0) { continue }
        $cudaReady = "$(& $Python -c "import torch; print(torch.cuda.is_available())")".Trim()
        if ($cudaReady -eq "True") { break }
    }
    if ($cudaReady -ne "True") { Fail "PyTorch cannot see the GPU. Update the NVIDIA driver and rerun." }
}
& $Python -m pip install --quiet numpy pyarrow
if ($LASTEXITCODE -ne 0) { Fail "pip install numpy pyarrow" }
$torchInfo = & $Python -c "import torch; print(torch.__version__, torch.version.cuda, torch.cuda.get_device_name(0))"
Step "PyTorch ready: $torchInfo"
if ($CheckOnly) {
    Step "check finished; rerun without -CheckOnly to download data and train"
    exit 0
}

$fineweb = "$Data\fineweb2_azj_Latn_000.parquet"
$wikiDump = "$Data\azwiki-latest-pages-articles.xml.bz2"
$wikiText = "$Data\azwiki.txt"
$tatoeba = "$Data\aze_sentences.tsv.bz2"
Download "https://huggingface.co/datasets/HuggingFaceFW/fineweb-2/resolve/main/data/azj_Latn/train/000_00000.parquet" $fineweb
Download "https://dumps.wikimedia.org/azwiki/latest/azwiki-latest-pages-articles.xml.bz2" $wikiDump
Download "https://downloads.tatoeba.org/exports/per_language/aze/aze_sentences.tsv.bz2" $tatoeba
if (-not (Test-Path $wikiText)) {
    Run-Logged "wiki_text" @("$Tools\wiki_text.py", $wikiDump, "--out", "$wikiText.tmp")
    Move-Item -Force "$wikiText.tmp" $wikiText
}

$corpus = "$Data\corpus"
if (-not (Test-Path "$corpus\eval.txt")) {
    Run-Logged "prepare_corpus" @(
        "$Tools\prepare_corpus.py", "--out-dir", $corpus,
        "--parquet", $fineweb, "--parquet-sentences", "$FinewebSentences",
        "--text", $wikiText,
        "--tsv", $tatoeba, "--tsv-language", "aze",
        "--folding", "$Tools\data\az_folding.tsv", "--fold-fraction", "$FoldFraction"
    )
}

$models = @()
foreach ($size in $Hidden) {
    $model = "$Runs\az_nwp_h$size.bin"
    $models += $model
    if (Test-Path "$model.done") { continue }
    Run-Logged "train_h$size" @(
        "$Tools\train_subword.py", "$corpus\train.txt", "--out", $model,
        "--hidden", "$size", "--epochs", "$Epochs", "--device", "cuda",
        "--checkpoint", "$Runs\az_nwp_h$size.pt"
    )
    New-Item -ItemType File -Force "$model.done" | Out-Null
}

$shipped = "$Repo\crates\predictor\data\az\nwp.bin"
$report = "$Runs\results.txt"
"Azerbaijani next-word model size comparison, $(Get-Date -Format s)`nGPU: $gpu`n" | Set-Content $report
foreach ($eval in @("eval", "eval_folded")) {
    Step "comparing models on $eval.txt"
    "== $eval.txt (first $EvalLimit sentences) ==" | Add-Content $report
    & $Python -u "$Tools\compare.py" $shipped @models --text "$corpus\$eval.txt" --limit $EvalLimit --threads 4 | Tee-Object -Variable lines
    $lines | Add-Content $report
}

if (Get-Command cargo -ErrorAction SilentlyContinue) {
    Step "measuring Rust latency per key"
    "== Rust latency per key ==" | Add-Content $report
    Push-Location $Repo
    & cargo run --release -p predictor --example nwp_latency -- $shipped @models --text "$corpus\eval.txt" --limit 2000 | Tee-Object -Variable lines
    Pop-Location
    $lines | Add-Content $report
} else {
    "== Rust latency: cargo not installed here; measure on the laptop that runs the app ==" | Add-Content $report
}
Get-Item (@($shipped) + $models) | ForEach-Object { "{0}: {1:N2} MB" -f $_.Name, ($_.Length / 1MB) } | Add-Content $report

Step "finished; results in $report"
Get-Content $report
