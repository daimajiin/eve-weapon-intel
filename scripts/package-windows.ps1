# Package the native Windows x64 release binaries produced by Cargo.
param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^\d+\.\d+\.\d+$')]
    [string]$Version
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$name = "eve-weapon-intel-v$Version-windows-x86_64"
$binDir = Join-Path $root "target/$target/release"
$distDir = Join-Path $root 'dist'
$workDir = Join-Path ([System.IO.Path]::GetTempPath()) ("eve-weapon-intel-" + [guid]::NewGuid().ToString())
$stage = Join-Path $workDir $name

try {
    New-Item -ItemType Directory -Force -Path $stage, $distDir | Out-Null
    Copy-Item -LiteralPath (Join-Path $binDir 'eve-log-parser.exe') -Destination (Join-Path $stage 'eve-weapon-intel.exe')
    Copy-Item -LiteralPath (Join-Path $binDir 'eve-log-parser-cli.exe') -Destination $stage
    Copy-Item -LiteralPath (Join-Path $root 'README.md'), (Join-Path $root 'LICENSE') -Destination $stage
    $archive = Join-Path $distDir "$name.zip"
    Compress-Archive -LiteralPath $stage -DestinationPath $archive -Force
    Write-Host "Created $archive"
} finally {
    if (Test-Path -LiteralPath $workDir) {
        Remove-Item -LiteralPath $workDir -Recurse -Force
    }
}
