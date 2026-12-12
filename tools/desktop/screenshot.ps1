# Saves a screenshot as a JPEG small enough to print in a CI log: of what
# the main window of the process named PROCESS shows, even under other
# windows, when it has one; of the whole screen otherwise. Wider pictures
# are scaled down to WIDTH pixels.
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
[DllImport("user32.dll")]
public static extern bool GetClientRect(IntPtr window, out RECT rect);
[DllImport("user32.dll")]
public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
'@

$shot = $null
if ($Process) {
    $window = Get-Process -Name $Process -ErrorAction SilentlyContinue |
        Where-Object MainWindowHandle -ne 0 | Select-Object -First 1 -ExpandProperty MainWindowHandle
    $client = New-Object Smoke.Window+RECT
    if ($window -and [Smoke.Window]::GetClientRect($window, [ref]$client) -and $client.Right -gt 0 -and $client.Bottom -gt 0) {
        # The window paints itself into the bitmap: other windows over it
        # do not matter. PW_CLIENTONLY | PW_RENDERFULLCONTENT, the second
        # for windows a GPU draws.
        $shot = New-Object System.Drawing.Bitmap $client.Right, $client.Bottom
        $graphics = [System.Drawing.Graphics]::FromImage($shot)
        $dc = $graphics.GetHdc()
        $painted = [Smoke.Window]::PrintWindow($window, $dc, 3)
        $graphics.ReleaseHdc($dc)
        $graphics.Dispose()
        if (-not $painted) {
            $shot = $null
        }
    }
}
if (-not $shot) {
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $shot = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [System.Drawing.Graphics]::FromImage($shot)
    $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
    $graphics.Dispose()
}

if ($shot.Width -gt $Width) {
    $scaled = New-Object System.Drawing.Bitmap $Width, ([int]($shot.Height * $Width / $shot.Width))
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
