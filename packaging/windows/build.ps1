param(
    [string]$Python = 'python',
    [string]$Inkscape = 'inkscape',
    [string]$MakeNSIS = 'makensis'
)

#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$target = 'x86_64-pc-windows-msvc'
Push-Location "$PSScriptRoot\..\.."
try {
    $metadata = cargo metadata --locked --format-version 1 --filter-platform $target | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object id -eq $metadata.resolve.root).version
    $stage = Join-Path $metadata.target_directory 'nuxshot-setup'
    $dist = Join-Path $PWD 'dist'
    New-Item -ItemType Directory -Force -Path $stage, $dist | Out-Null
    $icon = Join-Path $stage 'nuxshot.ico'
    $resource = Join-Path $stage 'nuxshot.res'
    $compiler = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\rc.exe" |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (!$compiler) { throw 'Install the Windows SDK resource compiler (rc.exe).' }
    & $Inkscape assets/icons/nuxshot.svg --export-width=256 "--export-filename=$stage\nuxshot.png"
    magick "$stage\nuxshot.png" -define icon:auto-resize=256,128,64,48,32,24,16 $icon
    & $compiler.FullName /nologo /fo $resource /i $stage "$PSScriptRoot\nuxshot.rc"
    cargo rustc --release --locked --target $target --bin nuxshot -- -C "link-arg=$resource"
    $binary = Join-Path $metadata.target_directory "$target\release\nuxshot.exe"
    if ((& $binary --version | Out-String).Trim() -ne "NuxShot $version") {
        throw 'The compiled binary failed its version check.'
    }
    cargo metadata --locked --offline --format-version 1 --filter-platform $target |
        & $Python -X utf8 scripts/licenses.py > "$stage\THIRD-PARTY-LICENSES.txt"
    $setup = Join-Path $dist "NuxShot-$version-windows-x64-setup.exe"
    & $MakeNSIS /V2 "/DVERSION=$version" "/DSTAGE=$stage" "/DBINARY=$binary" "/DSETUP=$setup" "$PSScriptRoot\setup.nsi"
    Get-Item -LiteralPath $setup
} finally {
    Pop-Location
}
