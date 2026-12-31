# Windows packaging

The supported build targets are `x86_64-pc-windows-msvc` and
`aarch64-pc-windows-msvc`.

## MSIX

Run this from PowerShell 7.4+ with the Windows SDK and either Inkscape or
ImageMagick installed.

```powershell
./packaging/windows/build-msix.ps1 -Target x86_64-pc-windows-msvc
./packaging/windows/build-msix.ps1 -Target aarch64-pc-windows-msvc
```

The result is an unsigned MSIX in `dist`. The package contains the executable,
license and third-party license inventory. Signing is a release-environment
step because the certificate is deployment-specific.

## NSIS

The x64 installer remains available when NSIS is installed.

```powershell
./packaging/windows/build.ps1 -Target x86_64-pc-windows-msvc
```

Windows ARM64 currently ships through MSIX and a portable binary archive. The
NSIS script still uses the x64 shell integration and therefore is intentionally
restricted to x64.
