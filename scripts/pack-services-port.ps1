param()

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root 'Cargo.toml'))) {
    throw "Could not find the project root (Cargo.toml) next to $PSScriptRoot"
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
$files = @(
    'patches\services-hooks.patch',
    'patches\services-hooks-rustyfiles-main.patch',
    'docs\SERVICES-PORT.md'
)

foreach ($item in $folders + $files) {
    $path = Join-Path $root $item
    if (-not (Test-Path -LiteralPath $path)) {
        throw "Missing required path: $path"
    }
}

$stage = Join-Path $env:TEMP ('rustyfiles-services-pack-' + [Guid]::NewGuid().ToString('N'))
$zip = Join-Path $root 'rustyfiles-services-port.zip'

try {
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    foreach ($folder in $folders) {
        $from = Join-Path $root $folder
        $to = Join-Path $stage $folder
        New-Item -ItemType Directory -Path (Split-Path -Parent $to) -Force | Out-Null
        Copy-Item -LiteralPath $from -Destination $to -Recurse -Force
    }
    foreach ($file in $files) {
        $from = Join-Path $root $file
        $to = Join-Path $stage $file
        New-Item -ItemType Directory -Path (Split-Path -Parent $to) -Force | Out-Null
        Copy-Item -LiteralPath $from -Destination $to -Force
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    if (Test-Path -LiteralPath $zip) {
        Remove-Item -LiteralPath $zip -Force
    }
    [System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [System.IO.Compression.CompressionLevel]::Optimal, $false)

    $archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $count = $archive.Entries.Count
    }
    finally {
        $archive.Dispose()
    }
    Write-Host "Created: $zip"
    Write-Host "Entries: $count"
}
finally {
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
}
