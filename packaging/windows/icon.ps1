# Inkscape ships a GUI .exe and a synchronous .com console launcher.
# PowerShell can return before the GUI export writes its output.
function Export-NuxShotIcon {
    param([string]$Destination, [int]$Size, [string]$Inkscape = 'inkscape')
    $source = (Resolve-Path 'assets/icons/nuxshot.svg').Path
    $converter = Get-Command $Inkscape -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($converter) {
        $console = [IO.Path]::ChangeExtension($converter.Source, '.com')
        if (Test-Path -LiteralPath $console) {
            & $console $source "--export-width=$Size" "--export-filename=$Destination"
        } else {
            $process = Start-Process -FilePath $converter.Source -ArgumentList @(
                "`"$source`"", "--export-width=$Size", "--export-filename=`"$Destination`""
            ) -Wait -PassThru
            if ($process.ExitCode -ne 0) { throw "Inkscape export failed for $Destination" }
        }
    } else {
        & magick -background none $source -resize "${Size}x${Size}" $Destination
    }
    if (!(Test-Path -LiteralPath $Destination -PathType Leaf) -or (Get-Item -LiteralPath $Destination).Length -lt 24) {
        throw "Icon export did not create $Destination"
    }
    $dimensions = (& magick identify -format '%wx%h' $Destination | Out-String).Trim()
    if ($dimensions -ne "${Size}x${Size}") { throw "Invalid icon size $dimensions for $Destination" }
}
