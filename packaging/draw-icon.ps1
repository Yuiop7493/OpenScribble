# Draws assets/openscribble.png (the window icon) with the same shapes as
# assets/openscribble.svg. Run from the repository root:
#   powershell -NoProfile -File packaging/draw-icon.ps1
param([string]$Out = "assets/openscribble.png", [int]$Size = 256)
Add-Type -AssemblyName System.Drawing

function Color($hex) { [System.Drawing.ColorTranslator]::FromHtml($hex) }
function Rounded($x, $y, $w, $h, $r) {
  $p = New-Object System.Drawing.Drawing2D.GraphicsPath
  $d = 2 * $r
  $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
  $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
  $p.CloseFigure(); $p
}
function Triangle($points) {
  $p = New-Object System.Drawing.Drawing2D.GraphicsPath
  $p.AddPolygon([System.Drawing.PointF[]]($points | ForEach-Object { New-Object System.Drawing.PointF $_[0], $_[1] })); $p
}

$bmp = New-Object System.Drawing.Bitmap $Size, $Size
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
$g.ScaleTransform($Size / 256, $Size / 256)
$g.FillPath((New-Object System.Drawing.SolidBrush (Color "#89b4fa")), (Rounded 0 0 256 256 56))
$g.FillPath((New-Object System.Drawing.SolidBrush (Color "#1e1e2e")), (Rounded 60 40 120 170 14))
$pen = New-Object System.Drawing.Pen (Color "#89b4fa"), 10
$pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round; $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
$g.DrawLine($pen, 84, 84, 156, 84); $g.DrawLine($pen, 84, 116, 156, 116); $g.DrawLine($pen, 84, 148, 128, 148)
$g.TranslateTransform(172, 152); $g.RotateTransform(35); $g.TranslateTransform(-172, -152)
$g.FillPath((New-Object System.Drawing.SolidBrush (Color "#f38ba8")), (Rounded 160 72 24 18 4))
$g.FillRectangle((New-Object System.Drawing.SolidBrush (Color "#f9e2af")), 160, 88, 24, 96)
$g.FillPath((New-Object System.Drawing.SolidBrush (Color "#fab387")), (Triangle @(@(160, 184), @(184, 184), @(172, 210))))
$g.FillPath((New-Object System.Drawing.SolidBrush (Color "#1e1e2e")), (Triangle @(@(167, 199), @(177, 199), @(172, 210))))
$g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
"{0}: {1:N1} KB" -f $Out, ((Get-Item $Out).Length / 1KB)
