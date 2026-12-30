# Scan the Windows download with Microsoft Defender, then start the program.
param([Parameter(Mandatory)][string]$Archive)
$ErrorActionPreference = 'Stop'
$work = Join-Path ([IO.Path]::GetTempPath()) "raydesk-check-$PID"
Expand-Archive -LiteralPath $Archive -DestinationPath $work

# An update may replace the scanner as well. Its service then restarts and drops the call, so ask again.
foreach ($attempt in 1..10) {
    try { Update-MpSignature -UpdateSource MMPC; break } catch { Write-Warning "$_"; Start-Sleep -Seconds 15 }
}
# Hosted runners exclude every drive from scanning and ignore unwanted programs.
Set-MpPreference -PUAProtection Enabled
$status = Get-MpComputerStatus
Write-Host "Defender signatures $($status.AntivirusSignatureVersion), $($status.AntivirusSignatureAge) day(s) old"
if ($status.AntivirusSignatureAge -gt 3) { throw 'Defender signatures are out of date' }

function Invoke-Scan([string]$Path) {
    # Scans without remediation also cover excluded folders and the inside of archives.
    $text = & "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" -Scan -ScanType 3 -File $Path -DisableRemediation | Out-String
    Write-Host $text
    @{ Code = $LASTEXITCODE; Text = $text }
}

# A scan that misses the standard test file says nothing about the programs.
$sample = Join-Path $work 'scanner-check.txt'
Set-Content -LiteralPath $sample -NoNewline -Encoding ascii -Value ('X5O!P%@AP[4\PZX54(P^)7CC)7}$' + 'EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*')
if ((Invoke-Scan $sample).Text -notmatch 'EICAR') { throw 'Defender did not report the standard test file' }
Remove-Item -LiteralPath $sample
foreach ($path in $work, (Resolve-Path -LiteralPath $Archive).Path) {
    if ((Invoke-Scan $path).Code -ne 0) { throw "Defender reported $path" }
}

$folder = (Get-ChildItem -LiteralPath $work -Directory).FullName
foreach ($flag in '--version', '--help') {
    # A pipe makes the shell wait for a program that has windows.
    & "$folder\raydesk.exe" $flag | Out-String | Write-Host
    if ($LASTEXITCODE -ne 0) { throw "raydesk.exe $flag exited with $LASTEXITCODE" }
}

$errors = Join-Path $work 'stderr.txt'
$desktop = Start-Process "$folder\raydesk.exe" -PassThru -RedirectStandardError $errors
$null = $desktop.Handle # Keeps the exit code readable after the process ends.

function Wait-Window([bool]$Open) {
    # The process outlives a failure to open its window, so look for the window itself.
    $deadline = (Get-Date).AddSeconds(60)
    do {
        Start-Sleep -Milliseconds 500
        $desktop.Refresh()
        if ($desktop.HasExited) { throw "raydesk.exe exited with $($desktop.ExitCode)" }
    } until (($desktop.MainWindowTitle -eq 'Raydesk') -eq $Open -or (Get-Date) -gt $deadline)
    if (($desktop.MainWindowTitle -eq 'Raydesk') -ne $Open) { throw "The window of raydesk.exe should be open: $Open" }
}

try {
    Wait-Window $true
    if ($desktop.WaitForExit(15000)) { throw "raydesk.exe exited with $($desktop.ExitCode)" }
    if (-not $desktop.CloseMainWindow()) { throw 'raydesk.exe did not take the request to close its window' }
    Wait-Window $false
    if ($desktop.WaitForExit(5000)) { throw 'raydesk.exe did not stay in the tray' }
    # Another start only asks the running program for its window.
    $second = Start-Process "$folder\raydesk.exe" -PassThru
    if (-not $second.WaitForExit(15000)) { $second.Kill(); throw 'A second raydesk.exe kept running' }
    Wait-Window $true
} finally {
    if (-not $desktop.HasExited) { $desktop.Kill() }
    Get-Content -LiteralPath $errors -ErrorAction SilentlyContinue
}
Write-Host 'Defender found nothing. The program starts, stays in the tray and comes back.'
