# 試作版の起動スクリプト(指示書 005 の C)。設定を聞き、照合データを作り、照合と再生を起動する。
param([switch]$Setup, [switch]$Window)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms

$App = Split-Path -Parent $MyInvocation.MyCommand.Path
$Data = Join-Path $env:LOCALAPPDATA 'vj-preview'
$CfgPath = Join-Path $Data 'config.json'
$LibDir = Join-Path $Data 'library'
$EmptyDir = Join-Path $Data 'empty'
New-Item -ItemType Directory -Force -Path $Data, $EmptyDir | Out-Null
$env:FFMPEG = Join-Path $App 'ffmpeg.exe'
$Player = Join-Path $App 'player.exe'
$Matcher = Join-Path $App 'matcher-live.exe'
$Builder = Join-Path $App 'build-library.exe'
$VideoExt = '.mp4', '.mkv', '.mov', '.webm', '.avi', '.m4v'

function Pick-Folder([string]$title, [string]$start) {
    $d = New-Object System.Windows.Forms.FolderBrowserDialog
    $d.Description = $title
    if ($start -and (Test-Path $start)) { $d.SelectedPath = $start }
    $top = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true }
    if ($d.ShowDialog($top) -eq 'OK') { return $d.SelectedPath }
    return $null
}

# 音声入力の一覧(名前と既定かどうか)。番号は機器の抜き差しで変わるので、設定には名前を保存する
function Get-Devices {
    $eap = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    $lines = & $Matcher --list-devices --json 2>$null
    $ErrorActionPreference = $eap
    $list = @()
    foreach ($l in $lines) { try { $list += ($l | ConvertFrom-Json) } catch {} }
    return ,$list
}

function Is-Number([string]$s) { return ($s -match '^\s*\d+\s*$') }

function Pick-Device($cfg) {
    $devs = Get-Devices
    if ($devs.Count -eq 0) { Write-Host '   (入力の一覧を取れません。既定の入力を使います)' -ForegroundColor Yellow; return '' }
    for ($i = 0; $i -lt $devs.Count; $i++) {
        $mark = if ($devs[$i].default) { ' [既定の入力]' } else { '' }
        Write-Host ("   {0,2}: {1}{2}" -f $i, $devs[$i].name, $mark)
    }
    while ($true) {
        $a = (Read-Host '   使う入力の番号(Enter = 既定の入力)').Trim()
        if (-not $a) { return '' }
        if ((Is-Number $a) -and [int]$a -lt $devs.Count) { return $devs[[int]$a].name }
        Write-Host "   $a は一覧にありません。上の番号から選んでください" -ForegroundColor Yellow
    }
}

# 保存されている音声入力を確かめる。古い設定(番号だけ)や見つからない名前は、既定の入力に落ちることを知らせる
function Check-Device($cfg) {
    if (-not $cfg.device) { return }
    if (Is-Number $cfg.device) {
        Write-Host "注意: 古い設定の音声入力の番号「$($cfg.device)」は使えません。既定の入力を使います(S で選び直せます)" -ForegroundColor Yellow
        $cfg.device = ''
        return
    }
    $devs = Get-Devices
    if ($devs.Count -gt 0 -and -not ($devs | Where-Object { $_.name -eq $cfg.device })) {
        Write-Host "注意: 音声入力「$($cfg.device)」が見つかりません。既定の入力を使います(機器をつなぐか、S で選び直す)" -ForegroundColor Yellow
    }
}

function Run-Setup($cfg) {
    Write-Host ''
    Write-Host '== 設定 ==' -ForegroundColor Cyan
    Write-Host '1) MV のフォルダを選んでください(ダイアログが開きます)'
    $mv = Pick-Folder 'MV(照合する動画)のフォルダ' $cfg.mv_dir
    if (-not $mv) { if ($cfg.mv_dir) { $mv = $cfg.mv_dir } else { throw 'MV のフォルダが選ばれていません' } }
    $cfg.mv_dir = $mv
    Write-Host "   MV: $mv"

    Write-Host '2) MV がない曲の間に流す動画のフォルダを選んでください(キャンセルすると黒画面)'
    $g = Pick-Folder 'MV がないときに流す動画のフォルダ(キャンセル = 黒)' $cfg.generic_dir
    $cfg.generic_dir = if ($g) { $g } else { '' }
    Write-Host ("   汎用素材: " + $(if ($g) { $g } else { '(なし・黒)' }))

    Write-Host '3) 音声入力'
    $cfg.device = Pick-Device $cfg

    Write-Host '4) 出力先のディスプレイ'
    $eap = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    & $Player live --list-displays 2>&1 | ForEach-Object { "$_" } | Where-Object { $_ -match 'ディスプレイ \d' } | ForEach-Object { Write-Host "   $_" }
    $ErrorActionPreference = $eap
    $a = Read-Host '   出力するディスプレイの番号(Enter = 0)'
    $cfg.display = if ($a.Trim()) { [int]$a } else { 0 }

    $cfg | ConvertTo-Json | Set-Content -Path $CfgPath -Encoding UTF8
    return $cfg
}

function Lib-Signature([string]$dir) {
    $files = Get-ChildItem -LiteralPath $dir -File -Recurse | Where-Object { $VideoExt -contains $_.Extension.ToLower() } | Sort-Object FullName
    return (($files | ForEach-Object { "$($_.FullName)|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)" }) -join "`n") + "`n" + $dir
}

function Ensure-Library($cfg) {
    $sig = Lib-Signature $cfg.mv_dir
    $sigPath = Join-Path $Data 'library.sig'
    $old = if (Test-Path $sigPath) { Get-Content -Raw -Path $sigPath -Encoding UTF8 } else { '' }
    if ($sig.Trim() -eq $old.Trim() -and (Test-Path $LibDir)) { Write-Host '照合データ: 変更なし'; return }
    $n = @(Get-ChildItem -LiteralPath $cfg.mv_dir -File -Recurse | Where-Object { $VideoExt -contains $_.Extension.ToLower() }).Count
    if ($n -eq 0) { throw "MV のフォルダに動画が見つかりません: $($cfg.mv_dir)(S で選び直す)" }
    Write-Host "照合データを作っています($n 本。1 本あたり数秒)…" -ForegroundColor Cyan
    if (Test-Path $LibDir) { Remove-Item -Recurse -Force $LibDir }
    & $Builder $cfg.mv_dir $LibDir
    if ($LASTEXITCODE -ne 0) { throw '照合データの作成に失敗しました' }
    Set-Content -Path $sigPath -Value $sig -Encoding UTF8
}

$cfg = [pscustomobject]@{ mv_dir = ''; generic_dir = ''; device = ''; display = 0 }
if (Test-Path $CfgPath) {
    $j = Get-Content -Raw -Path $CfgPath -Encoding UTF8 | ConvertFrom-Json
    foreach ($k in 'mv_dir', 'generic_dir', 'device', 'display') { if ($null -ne $j.$k) { $cfg.$k = $j.$k } }
}
if ($Setup -or -not $cfg.mv_dir -or -not (Test-Path $cfg.mv_dir)) { $cfg = Run-Setup $cfg }
Check-Device $cfg

while ($true) {
    Write-Host ''
    Write-Host '== いまの設定 ==' -ForegroundColor Cyan
    Write-Host "  MV          : $($cfg.mv_dir)"
    Write-Host ("  汎用素材    : " + $(if ($cfg.generic_dir) { $cfg.generic_dir } else { '(なし・黒)' }))
    Write-Host ("  音声入力    : " + $(if ($cfg.device) { $cfg.device } else { '既定の入力' }))
    $gn = if ($cfg.generic_dir -and (Test-Path $cfg.generic_dir)) { @(Get-ChildItem -LiteralPath $cfg.generic_dir -File -Recurse | Where-Object { $VideoExt -contains $_.Extension.ToLower() }).Count } else { 0 }
    if ($cfg.generic_dir) { Write-Host "  (汎用素材の動画 $gn 本)" }
    Write-Host "  ディスプレイ: $($cfg.display)"
    Write-Host ''
    Write-Host '  Enter = フルスクリーンで開始   W = 窓で試す   S = 設定し直す   Q = やめる'
    $a = if ($Window) { 'w' } else { (Read-Host '>').Trim().ToLower() }
    if ($a -eq 'q') { exit 0 }
    if ($a -eq 's') { $cfg = Run-Setup $cfg; Check-Device $cfg; continue }

    Ensure-Library $cfg

    # 照合の側の起動コマンドは .cmd に書く(空白や日本語を含むパスの引用符が崩れないように)
    # 音声入力は名前で、環境変数で渡す(.cmd に書くと日本語や記号が崩れることがある)
    $env:MATCHER_DEVICE = $cfg.device
    $dev = ''
    $cmdPath = Join-Path $Data 'run_matcher.cmd'
    $log = Join-Path $Data 'matcher.log'
    $body = "@echo off`r`nchcp 65001 >nul`r`nset FFMPEG=$($env:FFMPEG)`r`n`"$Matcher`" `"$LibDir`"$dev 2>`"$log`"`r`n"
    [System.IO.File]::WriteAllText($cmdPath, $body, (New-Object System.Text.UTF8Encoding($false)))

    $gen = if ($cfg.generic_dir -and (Test-Path $cfg.generic_dir)) { $cfg.generic_dir } else { $EmptyDir }
    $argStr = "live `"$gen`" --display $($cfg.display) --from-cmd `"\`"$cmdPath\`"`""
    if ($a -eq 'w') { $argStr += ' --window --status' }

    Write-Host ''
    Write-Host '起動します。キー: ←→ ナッジ / ↑↓ 遅延補正 / D MVを下げる / R 再ロック / H 状態表示 / F フルスクリーン切替 / Esc 2回 終了' -ForegroundColor Yellow
    $p = Start-Process -FilePath $Player -ArgumentList $argStr -NoNewWindow -Wait -PassThru -RedirectStandardError (Join-Path $Data 'player.log')
    Write-Host "終了しました(ログ: $Data)"
    if ($Window) { exit 0 }
}
