$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:TEMP 'VOXLINE-vbcable-install'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$zip = Join-Path $dir 'VBCABLE_Driver_Pack46.zip'

# Always fetch the package from VB-Audio's official download server. It is not
# bundled or redistributed with VOXLINE; the vendor setup window remains visible
# so the user can review it and choose how to proceed.
& curl.exe -L --fail --silent --show-error --max-time 300 -o $zip 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'
if ($LASTEXITCODE -ne 0) { exit 20 }
try {
  Expand-Archive -LiteralPath $zip -DestinationPath $dir -Force
} catch {
  exit 21
}
$setup = Join-Path $dir 'VBCABLE_Setup_x64.exe'
if (-not (Test-Path -LiteralPath $setup)) { exit 22 }
try {
  $process = Start-Process -FilePath $setup -WorkingDirectory $dir -Verb RunAs -Wait -PassThru -ErrorAction Stop
  exit $process.ExitCode
} catch {
  exit 23
}
