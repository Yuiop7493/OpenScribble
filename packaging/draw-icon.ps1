# Draws assets/openscribble.png (the window icon) and assets/openscribble.ico
# (the installer and its shortcuts) with the same shapes as
# assets/openscribble.svg. Run from the repository root:
#   powershell -NoProfile -File packaging/draw-icon.ps1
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

# The icon as a PNG, $size pixels wide.
function Draw([int]$size) {
  $bmp = New-Object System.Drawing.Bitmap $size, $size
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $g.ScaleTransform($size / 256, $size / 256)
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
  $stream = New-Object System.IO.MemoryStream
  $bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
  , $stream.ToArray()
}

$folder = Join-Path (Get-Location) "assets"
[System.IO.File]::WriteAllBytes("$folder\openscribble.png", (Draw 256))

# An .ico: a header, the list of the pictures, then the pictures (PNG).
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$pictures = $sizes | ForEach-Object { , (Draw $_) }
$ico = New-Object System.IO.BinaryWriter (New-Object System.IO.MemoryStream)
foreach ($number in 0, 1, $sizes.Count) { $ico.Write([uint16]$number) }
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
  $side = [byte]($sizes[$i] % 256)  # 0 stands for 256
  foreach ($number in $side, $side, 0, 0) { $ico.Write([byte]$number) }
  foreach ($number in 1, 32) { $ico.Write([uint16]$number) }
  foreach ($number in $pictures[$i].Length, $offset) { $ico.Write([uint32]$number) }
  $offset += $pictures[$i].Length
}
foreach ($picture in $pictures) { $ico.Write([byte[]]$picture) }
[System.IO.File]::WriteAllBytes("$folder\openscribble.ico", $ico.BaseStream.ToArray())
Get-Item "$folder\openscribble.*" | ForEach-Object { "{0}: {1:N1} KB" -f $_.Name, ($_.Length / 1KB) }
