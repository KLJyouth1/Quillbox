# Run cargo inside a pure-PowerShell MSVC environment (no cmd.exe required).
# Useful on machines where vcvars64.bat cannot be invoked from the calling shell
# (e.g. PowerShell-only agent sandboxes where `cmd /c` is blocked).
# Usage: powershell -NoProfile -File scripts/cargo-msvc.ps1 test -p quillbox-core
# Note: intentionally NO param() block so $args receives every token verbatim
# (including `-p`, `--lib`, `-D`, etc.) without PowerShell parameter-binding eating flags.
$ErrorActionPreference = "Stop"

$vsCandidates = @(
    "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\BuildTools",
    "${env:ProgramFiles}\Microsoft Visual Studio\2022\BuildTools",
    "${env:ProgramFiles}\Microsoft Visual Studio\2022\Community",
    "${env:ProgramFiles}\Microsoft Visual Studio\2022\Professional",
    "${env:ProgramFiles}\Microsoft Visual Studio\2022\Enterprise"
)

$msvcRoot = $null
foreach ($vs in $vsCandidates) {
    $tools = Join-Path $vs "VC\Tools\MSVC"
    if (Test-Path $tools) {
        $verDir = Get-ChildItem $tools -Directory |
            Sort-Object { [version]($_.Name -replace '[^\d.].*$', '') } -Descending |
            Select-Object -First 1
        if ($verDir) { $msvcRoot = $verDir.FullName; break }
    }
}

if (-not $msvcRoot) {
    Write-Error "[quillbox] MSVC toolset not found under VS 2022. Install Visual Studio C++ Build Tools."
    exit 1
}

$kitsRoot = "${env:ProgramFiles(x86)}\Windows Kits\10"
$sdkVer = $null
if (Test-Path "$kitsRoot\Include") {
    $sdkVer = Get-ChildItem "$kitsRoot\Include" -Directory |
        Where-Object { $_.Name -like "10.*" } |
        Sort-Object { [version]$_.Name } -Descending |
        Select-Object -First 1 -ExpandProperty Name
}
if (-not $sdkVer) {
    Write-Error "[quillbox] Windows 10/11 SDK not found under $kitsRoot."
    exit 1
}

$vcRoot = Split-Path (Split-Path $msvcRoot -Parent) -Parent
$binDir = Join-Path $msvcRoot "bin\Hostx64\x64"
$env:VCINSTALLDIR = $vcRoot + "\"
$env:VCToolsInstallDir = $msvcRoot + "\"
$env:WindowsSdkDir = $kitsRoot + "\"
$env:WindowsSDKVersion = $sdkVer + "\"

$includes = @(
    "$msvcRoot\include",
    "$kitsRoot\Include\$sdkVer\ucrt",
    "$kitsRoot\Include\$sdkVer\shared",
    "$kitsRoot\Include\$sdkVer\um",
    "$kitsRoot\Include\$sdkVer\winrt",
    "$kitsRoot\Include\$sdkVer\cppwinrt"
) -join ";"
$libs = @(
    "$msvcRoot\lib\x64",
    "$kitsRoot\Lib\$sdkVer\ucrt\x64",
    "$kitsRoot\Lib\$sdkVer\um\x64"
) -join ";"

$env:INCLUDE = if ($env:INCLUDE) { "$includes;$($env:INCLUDE)" } else { $includes }
$env:LIB = if ($env:LIB) { "$libs;$($env:LIB)" } else { $libs }
$env:PATH = "$binDir;$kitsRoot\bin\$sdkVer\x64;$($env:PATH)"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = Join-Path $binDir "link.exe"
if (-not $env:CC) { $env:CC = Join-Path $binDir "cl.exe" }
if (-not $env:CXX) { $env:CXX = Join-Path $binDir "cl.exe" }

$cargoArgs = @($args)
if ($cargoArgs.Count -eq 0) {
    $cargoArgs = @("build")
}

& cargo @cargoArgs
exit $LASTEXITCODE
