# Builds glass_src/icon.ico (multi-size) and glass_src/src/icon_128.rgba from glass_src/icon.png
Add-Type -AssemblyName System.Drawing

$root = Split-Path $PSScriptRoot -Parent
$srcPath = Join-Path $root 'icon.png'
$icoPath = Join-Path $root 'icon.ico'
$rgbaPath = Join-Path $root 'src\icon_128.rgba'

$src = [System.Drawing.Bitmap]::FromFile($srcPath)

function Resize-Icon([System.Drawing.Bitmap]$source, [int]$size) {
  $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
  $g.Clear([System.Drawing.Color]::Transparent)
  $attr = New-Object System.Drawing.Imaging.ImageAttributes
  $attr.SetWrapMode([System.Drawing.Drawing2D.WrapMode]::TileFlipXY)
  $dest = New-Object System.Drawing.Rectangle(0, 0, $size, $size)
  $g.DrawImage($source, $dest, 0, 0, $source.Width, $source.Height, [System.Drawing.GraphicsUnit]::Pixel, $attr)
  $g.Dispose()
  $attr.Dispose()
  return $bmp
}

function Get-PngBytes([System.Drawing.Bitmap]$bmp) {
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  $b = $ms.ToArray()
  $ms.Dispose()
  return ,$b
}

function Get-Pixels([System.Drawing.Bitmap]$bmp) {
  $rect = New-Object System.Drawing.Rectangle(0, 0, $bmp.Width, $bmp.Height)
  $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $raw = New-Object byte[] ($data.Stride * $bmp.Height)
  [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
  $stride = $data.Stride
  $bmp.UnlockBits($data)
  return @{ Bytes = $raw; Stride = $stride }
}

function Get-DibBytes([System.Drawing.Bitmap]$bmp) {
  $w = $bmp.Width; $h = $bmp.Height
  $px = Get-Pixels $bmp
  $raw = $px.Bytes; $stride = $px.Stride
  $maskRow = [int]([math]::Floor(($w + 31) / 32) * 4)
  $imgSize = $w * $h * 4 + $maskRow * $h
  $ms = New-Object System.IO.MemoryStream
  $bw = New-Object System.IO.BinaryWriter($ms)
  $bw.Write([uint32]40)
  $bw.Write([int32]$w)
  $bw.Write([int32]($h * 2))
  $bw.Write([uint16]1)
  $bw.Write([uint16]32)
  $bw.Write([uint32]0)
  $bw.Write([uint32]$imgSize)
  $bw.Write([int32]0); $bw.Write([int32]0); $bw.Write([uint32]0); $bw.Write([uint32]0)
  for ($y = $h - 1; $y -ge 0; $y--) { $bw.Write($raw, $y * $stride, $w * 4) }
  for ($y = $h - 1; $y -ge 0; $y--) {
    $row = New-Object byte[] $maskRow
    for ($x = 0; $x -lt $w; $x++) {
      $a = $raw[$y * $stride + $x * 4 + 3]
      if ($a -lt 128) {
        $i = [int][math]::Floor($x / 8)
        $row[$i] = [byte]($row[$i] -bor (0x80 -shr ($x % 8)))
      }
    }
    $bw.Write($row)
  }
  $bw.Flush()
  $b = $ms.ToArray()
  $bw.Dispose(); $ms.Dispose()
  return ,$b
}

$sizes = @(16, 20, 24, 32, 40, 48, 64, 128, 256)
$images = @()
foreach ($s in $sizes) {
  $bmp = Resize-Icon $src $s
  if ($s -ge 256) { $bytes = Get-PngBytes $bmp } else { $bytes = Get-DibBytes $bmp }
  $images += [pscustomobject]@{ Size = $s; Bytes = $bytes }
  if ($s -eq 128) {
    $px = Get-Pixels $bmp
    $rgba = $px.Bytes
    for ($i = 0; $i -lt $rgba.Length; $i += 4) {
      $t = $rgba[$i]; $rgba[$i] = $rgba[$i + 2]; $rgba[$i + 2] = $t
    }
    [System.IO.File]::WriteAllBytes($rgbaPath, $rgba)
  }
  if ($s -eq 256) {
    $bmp.Save((Join-Path $env:LOCALAPPDATA 'Temp\opencode\icon_256_preview.png'), [System.Drawing.Imaging.ImageFormat]::Png)
  }
  $bmp.Dispose()
}

$ms = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter($ms)
$bw.Write([uint16]0)
$bw.Write([uint16]1)
$bw.Write([uint16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($im in $images) {
  $d = if ($im.Size -ge 256) { 0 } else { $im.Size }
  $bw.Write([byte]$d)
  $bw.Write([byte]$d)
  $bw.Write([byte]0)
  $bw.Write([byte]0)
  $bw.Write([uint16]1)
  $bw.Write([uint16]32)
  $bw.Write([uint32]$im.Bytes.Length)
  $bw.Write([uint32]$offset)
  $offset += $im.Bytes.Length
}
foreach ($im in $images) { $bw.Write([byte[]]$im.Bytes) }
$bw.Flush()
[System.IO.File]::WriteAllBytes($icoPath, $ms.ToArray())
$bw.Dispose(); $ms.Dispose()
$src.Dispose()
Write-Output ("icon.ico written: {0} bytes, {1} images" -f (Get-Item $icoPath).Length, $images.Count)
Write-Output ("icon_128.rgba written: {0} bytes" -f (Get-Item $rgbaPath).Length)
