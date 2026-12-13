<#
Build CPG Arena 3D and put together a folder (and a zip) to hand out to
students. They need nothing else: one program, no Rust, no Python.

    powershell -ExecutionPolicy Bypass -File package.ps1

Creates dist/CPG-Arena-3D with
    arena3d.exe          the arena: double-click it
    creatures3d/         the students' folder: animals (and an arm) to start from
    trained-examples/    trained animals to look at (open with Browse...)
    README.md            for students (STUDENTS.md)
    GUIDE.md             the full guide (README.md)
and zips it to dist/CPG-Arena-3D.zip.
#>
Set-Location $PSScriptRoot

# Not under $ErrorActionPreference = "Stop": cargo writes its progress to stderr.
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
$ErrorActionPreference = "Stop"

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot "target" }
$exe = Join-Path $target "release\arena3d.exe"
$from = Join-Path $PSScriptRoot "creatures3d"
$dist = Join-Path $PSScriptRoot "dist"
$out = Join-Path $dist "CPG-Arena-3D"
$zip = Join-Path $dist "CPG-Arena-3D.zip"

if (Test-Path $out) { Remove-Item -Recurse -Force $out }
$students = Join-Path $out "creatures3d"
$trained = Join-Path $out "trained-examples"
New-Item -ItemType Directory -Force $students, $trained | Out-Null

Copy-Item $exe $out
# The students' folder: untrained animals only, so that they train their own.
# Every animal is one file: its body and its movement.
foreach ($name in "dog.toml", "lizard.toml", "trex.toml", "worm.toml", "tripod.toml", "fiddler-crab.toml", "robot-arm.toml") {
    Copy-Item (Join-Path $from $name) $students
}
# Trained ones to look at: one for each task.
$examples = @(
    "trotter.toml", "mutant.toml", "tripod-race.toml", "fiddler-crab-race.toml", "rex.toml", "stander.toml", "jumper.toml", "spinner.toml", "robot-arm-draw.toml"
)
foreach ($name in $examples) {
    Copy-Item (Join-Path $from $name) $trained
}
Copy-Item (Join-Path $PSScriptRoot "STUDENTS.md") (Join-Path $out "README.md")
Copy-Item (Join-Path $PSScriptRoot "README.md") (Join-Path $out "GUIDE.md")

if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $out -DestinationPath $zip

Write-Output ""
Write-Output "Folder: $out"
Write-Output ("Zip:    {0} ({1:N1} MB)" -f $zip, ((Get-Item $zip).Length / 1MB))
