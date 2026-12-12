# Saves a screenshot as a JPEG small enough to print in a CI log: of the
# main window of the process named PROCESS when it has one (moved inside
# the screen first if it sticks out), of the whole screen otherwise. Wider
# pictures are scaled down to WIDTH pixels.
#
# Usage: powershell -File tools/desktop/screenshot.ps1 OUT.jpg [PROCESS] [WIDTH]
param(
    [Parameter(Mandatory)][string]$Out,
    [string]$Process = '',
    [int]$Width = 1000
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -Namespace Smoke -Name Window -MemberDefinition @'
public struct RECT { public int Left, Top, Right, Bottom; }
[DllImport("dwmapi.dll")]
public static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out RECT rect, int size);
[DllImport("user32.dll")]
public static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
'@

# The window's frame as drawn, without the invisible borders for resizing.
function Get-Frame([IntPtr]$window) {
    $rect = New-Object Smoke.Window+RECT
    $DWMWA_EXTENDED_FRAME_BOUNDS = 9
    if ([Smoke.Window]::DwmGetWindowAttribute($window, $DWMWA_EXTENDED_FRAME_BOUNDS, [ref]$rect, 16) -ne 0) {
        return $null
    }
    [System.Drawing.Rectangle]::FromLTRB($rect.Left, $rect.Top, $rect.Right, $rect.Bottom)
}

$screen = [System.Windows.Forms.Screen]::PrimaryScreen
$area = $screen.Bounds
if ($Process) {
    $window = Get-Process -Name $Process -ErrorAction SilentlyContinue |
        Where-Object MainWindowHandle -ne 0 | Select-Object -First 1 -ExpandProperty MainWindowHandle
    if ($window) {
        $frame = Get-Frame $window
        if ($frame -and -not $screen.WorkingArea.Contains($frame)) {
            $SWP_NOSIZE_NOZORDER_NOACTIVATE = 0x15
            [void][Smoke.Window]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, 0, 0, $SWP_NOSIZE_NOZORDER_NOACTIVATE)
            Start-Sleep -Milliseconds 500
            $frame = Get-Frame $window
        }
        if ($frame) {
            $area = [System.Drawing.Rectangle]::Intersect($frame, $screen.Bounds)
        }
    }
}

$shot = New-Object System.Drawing.Bitmap $area.Width, $area.Height
$graphics = [System.Drawing.Graphics]::FromImage($shot)
$graphics.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
$graphics.Dispose()

if ($area.Width -gt $Width) {
    $scaled = New-Object System.Drawing.Bitmap $Width, ([int]($area.Height * $Width / $area.Width))
    $graphics = [System.Drawing.Graphics]::FromImage($scaled)
    $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $graphics.DrawImage($shot, 0, 0, $scaled.Width, $scaled.Height)
    $graphics.Dispose()
    $shot = $scaled
}

$jpeg = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
$quality = New-Object System.Drawing.Imaging.EncoderParameters 1
$quality.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), ([long]70)
$shot.Save($Out, $jpeg, $quality)
