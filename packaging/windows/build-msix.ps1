param(
    [string]$Target = 'x86_64-pc-windows-msvc'
)

#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

function Initialize-VisualStudioToolchain([string]$Architecture) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (!(Test-Path $vswhere)) { return }
    $requirement = if ($Architecture -eq 'arm64') {
        'Microsoft.VisualStudio.Component.VC.Tools.ARM64'
    } else {
        'Microsoft.VisualStudio.Component.VC.Tools.x86.x64'
    }
    $vs = & $vswhere -latest -products * -requires $requirement -property installationPath
    if (!$vs) { return }
    $devcmd = Join-Path $vs 'Common7\Tools\VsDevCmd.bat'
    cmd /c "`"$devcmd`" -arch=$Architecture -host_arch=x64 >nul && set" | ForEach-Object {
        if ($_ -match '^(.*?)=(.*)$') { Set-Item -Path "env:$($matches[1])" -Value $matches[2] }
    }
}

function Get-PortableExecutableMachine([string]$Path) {
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 0x40 -or $bytes[0] -ne 0x4d -or $bytes[1] -ne 0x5a) {
        throw "The compiled binary is not a valid PE executable: $Path"
    }
    $peOffset = [int][BitConverter]::ToUInt32($bytes, 0x3c)
    if ($peOffset -gt $bytes.Length - 6 -or
        $bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or
        $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
        throw "The compiled binary has an invalid PE header: $Path"
    }
    return [BitConverter]::ToUInt16($bytes, $peOffset + 4)
}

Push-Location "$PSScriptRoot\..\.."
try {
    $metadata = cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'nuxshot').version
    $arch = switch ($Target) {
        'x86_64-pc-windows-msvc' { 'x64' }
        'aarch64-pc-windows-msvc' { 'arm64' }
        default { throw "Unsupported Windows target: $Target" }
    }
    $processor = switch ($arch) {
        'x64' { 'x64' }
        'arm64' { 'arm64' }
    }
    Initialize-VisualStudioToolchain $arch
    $appxVersion = "$version.0"
    $targetDirectory = [string]$metadata.target_directory
    $binary = Join-Path $targetDirectory "$Target\release\nuxshot.exe"
    $stage = Join-Path $targetDirectory "nuxshot-msix-$arch"
    $dist = Join-Path $PWD 'dist'
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force -Path "$stage\Assets", $dist | Out-Null

    & cargo build --release --locked --target $Target --bin nuxshot
    if (!(Test-Path $binary)) { throw "Compiled binary is missing: $binary" }
    $machine = Get-PortableExecutableMachine $binary
    $expectedMachine = if ($arch -eq 'arm64') { 0xaa64 } else { 0x8664 }
    if ($machine -ne $expectedMachine) {
        throw "The compiled binary architecture check failed. Expected PE machine 0x$('{0:x4}' -f $expectedMachine), got 0x$('{0:x4}' -f $machine)."
    }
    if ($arch -eq 'x64') {
        $versionOutput = ((& $binary --version | Out-String).Trim())
        $expectedVersion = "NuxShot $version"
        if ($versionOutput -ne $expectedVersion) {
            throw "The compiled binary version check failed. Expected '$expectedVersion', got '$versionOutput'."
        }
    } else {
        Write-Host "Skipping ARM64 executable launch on x64 runner after PE architecture validation."
    }

    . "$PSScriptRoot\icon.ps1"
    Export-NuxShotIcon "$stage\Assets\StoreLogo.png" 256
    Export-NuxShotIcon "$stage\Assets\Square150x150Logo.png" 150
    Export-NuxShotIcon "$stage\Assets\Square44x44Logo.png" 44

    Copy-Item LICENSE "$stage\LICENSE"
    cargo metadata --locked --offline --format-version 1 --filter-platform $Target |
        & python -X utf8 scripts/licenses.py | Set-Content -Encoding utf8 "$stage\THIRD-PARTY-LICENSES.txt"
    @"
<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
         xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
         IgnorableNamespaces="uap rescap">
  <Identity Name="io.github.sun2ot.nuxshot" Publisher="CN=sun2ot" Version="$appxVersion" ProcessorArchitecture="$processor" />
  <Properties>
    <DisplayName>NuxShot</DisplayName>
    <PublisherDisplayName>sun2ot</PublisherDisplayName>
    <Description>NuxShot screenshot and annotation tool</Description>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.26100.0" />
  </Dependencies>
  <Resources><Resource Language="zh-CN" /></Resources>
  <Applications>
    <Application Id="NuxShot" Executable="nuxshot.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="NuxShot" Description="Screenshot and annotation tool"
                          BackgroundColor="#202020"
                          Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\Square44x44Logo.png" />
    </Application>
  </Applications>
  <Capabilities><rescap:Capability Name="runFullTrust" /></Capabilities>
</Package>
"@ | Set-Content -Encoding utf8 "$stage\AppxManifest.xml"
    Copy-Item $binary "$stage\nuxshot.exe"

    $makeAppx = Get-Command makeappx.exe -ErrorAction SilentlyContinue
    if (!$makeAppx) {
        $makeAppx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" |
            Sort-Object FullName -Descending | Select-Object -First 1
    }
    if (!$makeAppx) { throw 'Windows SDK makeappx.exe is required.' }
    $makeAppxPath = if ($makeAppx.PSObject.Properties.Name -contains 'Path') {
        [string]$makeAppx.Path
    } else {
        [string]$makeAppx.FullName
    }
    if ([string]::IsNullOrWhiteSpace($makeAppxPath)) {
        throw 'Windows SDK makeappx.exe path could not be resolved.'
    }
    $output = Join-Path $dist "NuxShot-$version-windows-$arch.msix"
    if (Test-Path $output) { Remove-Item -Force $output }
    & $makeAppxPath pack /o /d $stage /p $output
    Get-FileHash $output -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLowerInvariant())  $(Split-Path -Leaf $output)" } |
        Set-Content -Encoding ascii "$output.sha256"
    $portable = Join-Path $dist "NuxShot-$version-windows-$arch-portable.zip"
    if (Test-Path $portable) { Remove-Item -Force $portable }
    Compress-Archive -Path "$stage\nuxshot.exe", "$stage\LICENSE", "$stage\THIRD-PARTY-LICENSES.txt" -DestinationPath $portable
    Get-FileHash $portable -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLowerInvariant())  $(Split-Path -Leaf $portable)" } |
        Set-Content -Encoding ascii "$portable.sha256"
    Get-Item -LiteralPath $output
    Get-Item -LiteralPath $portable
} finally {
    Pop-Location
}
