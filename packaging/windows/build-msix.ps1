param([string]$Target = "x86_64-pc-windows-msvc")
$ErrorActionPreference = "Stop"
& scripts/cargo.sh build --release --target $Target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "Binary ready for WiX/MSIX packaging: target/$Target/release/nuxshot.exe"
