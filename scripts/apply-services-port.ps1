param(
    [Parameter(Position = 0)]
    [string]$Target = 'D:\app\rustyfiles-main (1)\rustyfiles-main'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path -LiteralPath (Join-Path $root 'Cargo.toml'))) {
    throw "Could not find the project root (Cargo.toml) next to $PSScriptRoot"
}
if (-not (Test-Path -LiteralPath $Target)) {
    throw "Target project folder not found: $Target"
}
$Target = (Resolve-Path -LiteralPath $Target).Path
if (-not (Test-Path -LiteralPath (Join-Path $Target 'Cargo.toml'))) {
    throw "Not a rustyfiles project (Cargo.toml is missing): $Target"
}

$folders = @(
    'crates\rf-services-app',
    'crates\share-core',
    'crates\rf-sysmon',
    'crates\rf-azkar',
    'crates\rf-sync',
    'crates\rf-device-sync',
    'crates\rf-docfetcher'
)
$patches = @(
    'patches\services-hooks-rustyfiles-main.patch',
    'patches\services-hooks.patch'
)

$sourceRoot = $root
$extracted = $null
$missing = @($folders + $patches | Where-Object {
    -not (Test-Path -LiteralPath (Join-Path $sourceRoot $_))
})
if ($missing.Count -gt 0) {
    $zip = Join-Path $root 'rustyfiles-services-port.zip'
    if (-not (Test-Path -LiteralPath $zip)) {
        throw "Missing required files and archive: $($missing -join ', ')"
    }
    $extracted = Join-Path $env:TEMP ('rustyfiles-services-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $extracted -Force | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::ExtractToDirectory($zip, $extracted)
    $sourceRoot = $extracted
}

try {
    $complete = $true
    foreach ($folder in $folders) {
        if (-not (Test-Path -LiteralPath (Join-Path $Target $folder))) {
            $complete = $false
        }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $Target 'crates\rf-app\src\services_bridge.rs'))) {
        $complete = $false
    }
    if (-not (Select-String -LiteralPath (Join-Path $Target 'Cargo.toml') -SimpleMatch 'crates/rf-services-app' -Quiet)) {
        $complete = $false
    }
    if ($complete) {
        Write-Host "Services are already installed in: $Target"
        exit 0
    }

    $patch = $null
    foreach ($candidate in $patches) {
        $path = Join-Path $sourceRoot $candidate
        if (-not (Test-Path -LiteralPath $path)) {
            continue
        }
        & git -C $Target apply --check --quiet $path 2>$null
        if ($LASTEXITCODE -eq 0) {
            $patch = $path
            break
        }
    }
    if (-not $patch) {
        throw "The Services hooks do not apply cleanly to $Target. Nothing was changed."
    }

    foreach ($folder in $folders) {
        $from = Join-Path $sourceRoot $folder
        $to = Join-Path $Target $folder
        if (Test-Path -LiteralPath $to) {
            Remove-Item -LiteralPath $to -Recurse -Force
        }
        New-Item -ItemType Directory -Path (Split-Path -Parent $to) -Force | Out-Null
        Copy-Item -LiteralPath $from -Destination $to -Recurse -Force
    }

    & git -C $Target apply $patch
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to apply the Services hooks patch: $patch"
    }

    Write-Host "Installed Services into: $Target"
    Write-Host "Crates copied: $($folders -join ', ')"
    Write-Host "Hooks patch: $patch"
    Write-Host "Build with: scripts\cargo-guard.cmd build -p rf-app --bin rustyfiles"
}
finally {
    if ($extracted -and (Test-Path -LiteralPath $extracted)) {
        Remove-Item -LiteralPath $extracted -Recurse -Force
    }
}
