$ErrorActionPreference = 'SilentlyContinue'
$names = 'voxline', 'voxline-overlay', 'voxline-tap-helper', 'voxline-asr'
$running = Get-Process -Name $names -ErrorAction SilentlyContinue
if (-not $running) { exit 0 }
$inner = "foreach (`$n in 'voxline-tap-helper.exe','voxline-overlay.exe','voxline-asr.exe','voxline.exe') { & taskkill.exe /F /IM `$n /T *> `$null }; exit 0"
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($inner))
try {
  Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded) -ErrorAction Stop
  exit 0
} catch {
  exit 1
}
