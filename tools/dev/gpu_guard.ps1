# Pauses RedCast's GPU work inside WSL while a named program (for example a game) is running, and resumes it after.
#
#   .\gpu_guard.ps1 -Process mygame           # process name without .exe
#   .\gpu_guard.ps1 -Process mygame -WslUser me -Distro Ubuntu-24.04
#
# Obsolete after the move to the native Windows engine (no WSL involved); kept for the Python engine on WSL2.
param(
    [Parameter(Mandatory = $true)][string]$Process,
    [string]$WslUser = $env:USERNAME,
    [string]$Distro = "Ubuntu-24.04"
)
$paused = $false
for ($i = 0; $i -lt 1080; $i++) {            # up to ~3 h, checking every 10 s
    $game = Get-Process -Name $Process -ErrorAction SilentlyContinue
    $busy = (wsl -d $Distro -u $WslUser -- pgrep -f "python.*nvbroadcast" 2>$null)
    if ($game -and -not $paused) {
        wsl -d $Distro -u $WslUser -- pkill -STOP -f "python.*nvbroadcast" 2>$null
        $paused = $true; "$(Get-Date -f T) $Process started: RedCast GPU work PAUSED"
    } elseif (-not $game -and $paused) {
        wsl -d $Distro -u $WslUser -- pkill -CONT -f "python.*nvbroadcast" 2>$null
        $paused = $false; "$(Get-Date -f T) $Process stopped: RedCast GPU work RESUMED"
    }
    if (-not $busy -and -not $paused) { "$(Get-Date -f T) nothing left to guard; watcher ends"; break }
    Start-Sleep -Seconds 10
}
