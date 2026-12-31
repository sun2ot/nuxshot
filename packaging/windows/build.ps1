param(
    [string]$Python = 'python',
    [string]$Inkscape = 'inkscape',
    [string]$MakeNSIS = 'makensis',
    [string]$Target = 'x86_64-pc-windows-msvc'
)

#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($Target -ne 'x86_64-pc-windows-msvc') { throw 'NSIS packaging currently targets x86_64. Use build-msix.ps1 for Windows ARM64.' }
$target = $Target

$makeNSISPath = $null
$command = Get-Command $MakeNSIS -ErrorAction SilentlyContinue
if ($command) {
    $makeNSISPath = $command.Source
}
if (!$makeNSISPath) {
    $candidates = @(
        (Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'),
        (Join-Path $env:ProgramFiles 'NSIS\makensis.exe')
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_) }
    if ($env:ChocolateyInstall) {
        $candidates += @(
            (Join-Path $env:ChocolateyInstall 'bin\makensis.exe'),
            (Join-Path $env:ChocolateyInstall 'lib\nsis\tools\makensis.exe')
        ) | Where-Object { Test-Path -LiteralPath $_ }
    }
    $makeNSISPath = $candidates | Select-Object -First 1
}
if (!$makeNSISPath) {
    throw "NSIS compiler '$MakeNSIS' was not found. Install NSIS or provide -MakeNSIS PATH."
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    $vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($vs) {
        $devcmd = Join-Path $vs 'Common7\Tools\VsDevCmd.bat'
        cmd /c "`"$devcmd`" -arch=x64 -host_arch=x64 >nul && set" | ForEach-Object {
            if ($_ -match '^(.*?)=(.*)$') { Set-Item -Path "env:$($matches[1])" -Value $matches[2] }
        }
    }
}
Push-Location "$PSScriptRoot\..\.."
try {
    $metadata = cargo metadata --locked --format-version 1 --filter-platform $target | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'nuxshot').version
    $stage = Join-Path $metadata.target_directory 'nuxshot-setup'
    $dist = Join-Path $PWD 'dist'
    New-Item -ItemType Directory -Force -Path $stage, $dist | Out-Null
    $icon = Join-Path $stage 'nuxshot.ico'
    $resource = Join-Path $stage 'nuxshot.res'
    $compiler = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\rc.exe" |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (!$compiler) { throw 'Install the Windows SDK resource compiler (rc.exe).' }
    . "$PSScriptRoot\icon.ps1"
    Export-NuxShotIcon "$stage\nuxshot.png" 256 $Inkscape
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
    & $makeNSISPath /V2 "/DVERSION=$version" "/DSTAGE=$stage" "/DBINARY=$binary" "/DSETUP=$setup" "$PSScriptRoot\setup.nsi"
    Get-FileHash $setup -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLowerInvariant())  $(Split-Path -Leaf $setup)" } |
        Set-Content -Encoding ascii "$setup.sha256"
    Get-Item -LiteralPath $setup
} finally {
    Pop-Location
}
