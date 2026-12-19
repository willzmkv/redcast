# Pausa as compilacoes/testes de GPU do RedCast no WSL enquanto vodka.exe (GTA) roda.
$paused = $false
for ($i = 0; $i -lt 1080; $i++) {            # ate ~3 h, checando a cada 10 s
    $game = Get-Process -Name vodka -ErrorAction SilentlyContinue
    $busy = (wsl -d Ubuntu-24.04 -u dejot -- pgrep -f "python.*nvbroadcast" 2>$null)
    if ($game -and -not $paused) {
        wsl -d Ubuntu-24.04 -u dejot -- pkill -STOP -f "python.*nvbroadcast" 2>$null
        $paused = $true; "$(Get-Date -f T) vodka.exe abriu: GPU do RedCast PAUSADA"
    } elseif (-not $game -and $paused) {
        wsl -d Ubuntu-24.04 -u dejot -- pkill -CONT -f "python.*nvbroadcast" 2>$null
        $paused = $false; "$(Get-Date -f T) vodka.exe fechou: GPU do RedCast RETOMADA"
    }
    if (-not $busy -and -not $paused) { "$(Get-Date -f T) nada mais rodando; vigia encerrado"; break }
    Start-Sleep -Seconds 10
}
