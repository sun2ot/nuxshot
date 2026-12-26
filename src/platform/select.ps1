Add-Type -AssemblyName System.Windows.Forms,System.Drawing
[Windows.Forms.Application]::EnableVisualStyles()
$screen = [Windows.Forms.SystemInformation]::VirtualScreen
$preview = [Drawing.Image]::FromFile($env:NUXSHOT_PREVIEW)
$form = New-Object Windows.Forms.Form
$form.Text = 'NuxShot'
$form.FormBorderStyle = 'None'
$form.StartPosition = 'Manual'
$form.AutoScaleMode = 'None'
$form.Bounds = $screen
$form.TopMost = $true
$form.KeyPreview = $true
$form.Cursor = [Windows.Forms.Cursors]::Cross
$flags = [Reflection.BindingFlags]'Instance,NonPublic'
$form.GetType().GetProperty('DoubleBuffered', $flags).SetValue($form, $true, $null)
$shade = New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(110, 8, 12, 23))
$outline = New-Object Drawing.Pen ([Drawing.Color]::FromArgb(57, 172, 255)), 2
$font = New-Object Drawing.Font 'Microsoft YaHei UI', 11
$selection = [Drawing.Rectangle]::Empty
$anchor = $null
$result = $null
$action = if ($env:NUXSHOT_DESTINATION) { '保存' } else { '复制' }

function Complete-Selection([bool]$saveAs) {
    if ($selection.IsEmpty) { return }
    $path = $null
    if ($saveAs) {
        $dialog = New-Object Windows.Forms.SaveFileDialog
        $dialog.Filter = 'PNG 图片|*.png'
        $dialog.FileName = 'NuxShot-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.png'
        $dialog.InitialDirectory = [Environment]::GetFolderPath('MyPictures')
        try {
            if ($dialog.ShowDialog($form) -ne 'OK') { return }
            $path = $dialog.FileName
        } finally {
            $dialog.Dispose()
        }
    }
    $script:result = @{
        left = $selection.Left
        top = $selection.Top
        width = $selection.Width
        height = $selection.Height
        path = $path
    }
    $form.Close()
}

$form.Add_Paint({
    $graphics = $_.Graphics
    $graphics.DrawImageUnscaled($preview, 0, 0)
    $graphics.FillRectangle($shade, $form.ClientRectangle)
    $hint = "拖动框选   ·   Ctrl+A 全屏   ·   Esc 取消"
    if (!$selection.IsEmpty) {
        $graphics.DrawImage($preview, $selection, $selection, [Drawing.GraphicsUnit]::Pixel)
        $graphics.DrawRectangle($outline, $selection)
        $hint = "$($selection.Width) × $($selection.Height)     双击或 Enter $action   ·   Ctrl+S 另存   ·   Esc 取消"
    }
    $size = $graphics.MeasureString($hint, $font)
    $monitor = [Windows.Forms.Screen]::FromPoint([Windows.Forms.Cursor]::Position).Bounds
    $left = [int]($monitor.Left - $screen.Left + ($monitor.Width - $size.Width) / 2)
    $top = $monitor.Top - $screen.Top + 32
    $graphics.FillRectangle([Drawing.Brushes]::Black, $left - 14, $top - 9, [int]$size.Width + 28, [int]$size.Height + 18)
    $graphics.DrawString($hint, $font, [Drawing.Brushes]::White, [single]$left, [single]$top)
})
$form.Add_MouseDown({
    if ($_.Button -eq 'Right') { $form.Close(); return }
    if ($_.Button -ne 'Left') { return }
    if ($_.Clicks -eq 2 -and $selection.Contains($_.Location)) {
        Complete-Selection $false
        return
    }
    $script:anchor = $_.Location
})
$form.Add_MouseMove({
    if ($null -eq $anchor) { return }
    $left = [Math]::Max(0, [Math]::Min($anchor.X, $_.X))
    $top = [Math]::Max(0, [Math]::Min($anchor.Y, $_.Y))
    $right = [Math]::Min($form.ClientSize.Width, [Math]::Max($anchor.X, $_.X))
    $bottom = [Math]::Min($form.ClientSize.Height, [Math]::Max($anchor.Y, $_.Y))
    if ($right -gt $left -and $bottom -gt $top) {
        $script:selection = [Drawing.Rectangle]::FromLTRB($left, $top, $right, $bottom)
        $form.Invalidate()
    }
})
$form.Add_MouseUp({ $script:anchor = $null })
$form.Add_KeyDown({
    if ($_.KeyCode -eq 'Escape') { $form.Close() }
    if ($_.KeyCode -eq 'Enter') { Complete-Selection $false }
    if ($_.Control -and $_.KeyCode -eq 'A') {
        $script:selection = $form.ClientRectangle
        $form.Invalidate()
    }
    if ($_.Control -and $_.KeyCode -eq 'S') { Complete-Selection $true }
})
$form.Add_Shown({ $form.Activate() })
try {
    [void]$form.ShowDialog()
    if ($null -ne $result) { $result | ConvertTo-Json -Compress }
} finally {
    $font.Dispose()
    $outline.Dispose()
    $shade.Dispose()
    $form.Dispose()
    $preview.Dispose()
}
