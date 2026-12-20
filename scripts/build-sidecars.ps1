[CmdletBinding()]
param(
    [string]$TargetTriple = "x86_64-pc-windows-msvc"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$binaries = Join-Path $root "src-tauri\binaries"

function Invoke-Cargo {
    param(
        [Parameter(Mandatory = $true)]
        [string[]]$CargoArgs
    )

    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $($CargoArgs -join ' ') failed with exit code $LASTEXITCODE"
    }
}

function Copy-Sidecar {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Source,
        [Parameter(Mandatory = $true)]
        [string]$Name
    )

    $sourcePath = Join-Path $root $Source
    if (-not (Test-Path -LiteralPath $sourcePath -PathType Leaf)) {
        throw "Expected build output was not found: $sourcePath"
    }

    $destination = Join-Path $binaries $Name
    Copy-Item -LiteralPath $sourcePath -Destination $destination -Force
    Write-Host "Staged $Name"
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo was not found. Install Rust from https://rustup.rs and open a new terminal."
}

New-Item -ItemType Directory -Force -Path $binaries | Out-Null
Push-Location $root
try {
    # The overlay helper links the main crate, whose Tauri build script reads
    # frontendDist. Make sure a clean checkout has a frontend build first.
    if (-not (Test-Path -LiteralPath (Join-Path $root "dist\index.html") -PathType Leaf)) {
        & npm.cmd run build
        if ($LASTEXITCODE -ne 0) {
            throw "npm run build failed with exit code $LASTEXITCODE"
        }
    }

    # Offline speech recognition sidecar.
    Invoke-Cargo @("build", "--release", "--manifest-path", "asr-sidecar\Cargo.toml")
    Copy-Sidecar -Source "asr-sidecar\target\release\voxline-asr.exe" -Name "voxline-asr-$TargetTriple.exe"

    # HID filtering helper. Builds that compile frida-sys also need LLVM/libclang;
    # set LIBCLANG_PATH if it is not discovered automatically.
    Invoke-Cargo @("build", "--release", "--manifest-path", "src-tauri\tap-helper\Cargo.toml")
    Copy-Sidecar -Source "src-tauri\tap-helper\target\release\voxline-tap-helper.exe" -Name "voxline-tap-helper-$TargetTriple.exe"

    # Overlay helper from the main Tauri crate.
    Invoke-Cargo @("build", "--release", "--manifest-path", "src-tauri\Cargo.toml", "--bin", "voxline-overlay")
    Copy-Sidecar -Source "src-tauri\target\release\voxline-overlay.exe" -Name "voxline-overlay-$TargetTriple.exe"
}
finally {
    Pop-Location
}

Write-Host "All sidecars are ready in $binaries"
