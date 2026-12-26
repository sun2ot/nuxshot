# Windows x64

Run the following from the repository root in PowerShell 7.4+ with Rust MSVC,
Windows SDK, Inkscape, ImageMagick, Python 3 and NSIS 3 on the build machine.

    ./packaging/windows/build.ps1

The per-user installer is written to `dist`. Launch NuxShot from the Start menu
on Windows 10/11. Drag to select or use Ctrl+A for the full desktop. Enter or
double-click copies the selection, Ctrl+S saves a PNG, and Esc cancels.

    nuxshot.exe capture [output.png]
    nuxshot.exe full [output.png]
    nuxshot.exe window [output.png]

The host uses Windows PowerShell and Windows Forms. Without a destination,
the full and window commands copy the screenshot to the clipboard.
