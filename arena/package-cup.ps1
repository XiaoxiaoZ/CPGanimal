<#
Build the Cup (the class competition) and put together a folder (and a zip)
for the teacher. It needs no Rust and no Python.

    powershell -ExecutionPolicy Bypass -File package-cup.ps1

Creates dist/CPG-Arena-Cup with
    arena-cup.exe   the program
    creatures/      the untrained example creatures (worm, walker, tailfin), to try a cup
    README.md       how to run the cup (CUP.md)
and zips it to dist/CPG-Arena-Cup.zip.
#>
Set-Location $PSScriptRoot

# Not under $ErrorActionPreference = "Stop": cargo writes its progress to stderr.
cargo build --release --bin arena-cup
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
$ErrorActionPreference = "Stop"

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot "target" }
$bin = Join-Path $target "release"
$dist = Join-Path $PSScriptRoot "dist"
$out = Join-Path $dist "CPG-Arena-Cup"
$zip = Join-Path $dist "CPG-Arena-Cup.zip"

if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force (Join-Path $out "creatures") | Out-Null

Copy-Item (Join-Path $bin "arena-cup.exe") $out
# The untrained examples in git (no [meta] table), as in the students' package.
foreach ($file in git ls-files creatures) {
    $source = Join-Path $PSScriptRoot $file
    if ($file -like "*.toml" -and -not (Select-String -Path $source -Pattern '^\[meta\]' -Quiet)) {
        Copy-Item $source (Join-Path $out "creatures")
    }
}
Copy-Item (Join-Path $PSScriptRoot "CUP.md") (Join-Path $out "README.md")

if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $out -DestinationPath $zip

Write-Output ""
Write-Output "Folder: $out"
Write-Output ("Zip:    {0} ({1:N1} MB)" -f $zip, ((Get-Item $zip).Length / 1MB))
