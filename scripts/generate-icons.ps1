<#
.SYNOPSIS
    Generates Windows (.ico), Linux (hicolor PNG/SVG), and macOS (1024px and 64px PNG) icon assets
    from canonical SVGs under data/icons/src/.

.DESCRIPTION
    Uses headless Chrome or Microsoft Edge with --default-background-color=00000000 so every
    rendered PNG preserves true 32-bit RGBA alpha transparency directly from the SVG sources.
    Windows .ico files embed 32-bit BGRA DIB frames for 16..128px and a PNG frame for 256px
    for full compatibility with Win32 LoadImageW, Explorer, rc.exe, and modern Windows 11.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$iconsDir = Join-Path $repoRoot "data\icons"
$srcDir   = Join-Path $iconsDir "src"
$winDir   = Join-Path $iconsDir "windows"
$linDir   = Join-Path $iconsDir "linux\hicolor"
$macDir   = Join-Path $iconsDir "macos"

$browser = @(
    "C:\Program Files\Google\Chrome\Application\chrome.exe",
    "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    "C:\Program Files\Microsoft\Edge\Application\msedge.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $browser) {
    throw "Could not find Chrome or Microsoft Edge to rasterize SVG icons."
}

Add-Type -AssemblyName System.Drawing

$tmpDir = Join-Path $env:TEMP ("keepassz-icon-gen-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir, $winDir, $macDir | Out-Null

function Render-SvgToPng {
    param(
        [string]$SvgPath,
        [int]$Size,
        [string]$OutPng
    )
    $outParent = Split-Path -Parent $OutPng
    New-Item -ItemType Directory -Force -Path $outParent | Out-Null

    $svgContent = [System.IO.File]::ReadAllText($SvgPath, [System.Text.Encoding]::UTF8)
    $htmlPath = Join-Path $tmpDir ("render_{0}_{1}.html" -f [System.IO.Path]::GetFileNameWithoutExtension($SvgPath), $Size)
    $html = @"
<!DOCTYPE html>
<html>
<head>
<meta charset="UTF-8">
<style>
  html, body { margin: 0; padding: 0; width: ${Size}px; height: ${Size}px; background: transparent; overflow: hidden; }
  svg { width: ${Size}px; height: ${Size}px; display: block; }
</style>
</head>
<body>$svgContent</body>
</html>
"@
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($htmlPath, $html, $utf8NoBom)

    $fileUri = "file:///" + ($htmlPath -replace '\\', '/')
    $proc = Start-Process -FilePath $browser -ArgumentList @(
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--hide-scrollbars",
        "--default-background-color=00000000",
        "--force-device-scale-factor=1",
        "--window-size=$Size,$Size",
        "--screenshot=$OutPng",
        $fileUri
    ) -PassThru -Wait -WindowStyle Hidden

    if ($proc.ExitCode -ne 0 -or -not (Test-Path $OutPng)) {
        throw "Failed to render $SvgPath at ${Size}x${Size} (exit=$($proc.ExitCode))"
    }
}

function Convert-PngToIcoDib {
    param([string]$PngPath)
    $bmp = New-Object System.Drawing.Bitmap($PngPath)
    try {
        $w = $bmp.Width
        $h = $bmp.Height
        $ms = New-Object System.IO.MemoryStream
        $bw = New-Object System.IO.BinaryWriter($ms)

        # BITMAPINFOHEADER (40 bytes), biHeight = 2 * h (XOR + AND masks)
        $bw.Write([uint32]40)
        $bw.Write([int32]$w)
        $bw.Write([int32]($h * 2))
        $bw.Write([uint16]1)     # biPlanes
        $bw.Write([uint16]32)    # biBitCount (BGRA)
        $bw.Write([uint32]0)     # BI_RGB
        $bw.Write([uint32]($w * $h * 4))
        $bw.Write([int32]0)
        $bw.Write([int32]0)
        $bw.Write([uint32]0)
        $bw.Write([uint32]0)

        # XOR bitmap (bottom-up BGRA)
        for ($y = $h - 1; $y -ge 0; $y--) {
            for ($x = 0; $x -lt $w; $x++) {
                $c = $bmp.GetPixel($x, $y)
                $bw.Write([byte]$c.B)
                $bw.Write([byte]$c.G)
                $bw.Write([byte]$c.R)
                $bw.Write([byte]$c.A)
            }
        }

        # AND mask (1bpp, bottom-up, rows padded to 4-byte boundary)
        $andStride = [int](([math]::Ceiling($w / 32.0)) * 4)
        for ($y = $h - 1; $y -ge 0; $y--) {
            $row = New-Object byte[] $andStride
            for ($x = 0; $x -lt $w; $x++) {
                if ($bmp.GetPixel($x, $y).A -eq 0) {
                    $byteIdx = [int][math]::Floor($x / 8)
                    $bitMask = [byte](0x80 -shr ($x % 8))
                    $row[$byteIdx] = $row[$byteIdx] -bor $bitMask
                }
            }
            $bw.Write($row)
        }
        $bw.Flush()
        return ,$ms.ToArray()
    } finally {
        $bmp.Dispose()
    }
}

function Write-IcoFile {
    param(
        [string[]]$PngPaths,
        [int[]]$Sizes,
        [string]$OutIco
    )
    $frames = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $Sizes.Count; $i++) {
        $sz = $Sizes[$i]
        $png = $PngPaths[$i]
        # Use PNG payload for 256px and 32-bit BGRA DIB for <=128px (maximum Win32 compatibility)
        [byte[]]$bytes = if ($sz -ge 256) {
            [System.IO.File]::ReadAllBytes($png)
        } else {
            Convert-PngToIcoDib -PngPath $png
        }
        [void]$frames.Add([pscustomobject]@{ Size = $sz; Data = $bytes })
    }

    $fs = [System.IO.File]::Create($OutIco)
    $bw = New-Object System.IO.BinaryWriter($fs)
    try {
        # ICONDIR header (6 bytes)
        $bw.Write([uint16]0)
        $bw.Write([uint16]1) # type = ICON
        $bw.Write([uint16]$frames.Count)

        $offset = 6 + (16 * $frames.Count)
        foreach ($f in $frames) {
            $dim = if ($f.Size -ge 256) { [byte]0 } else { [byte]$f.Size }
            $bw.Write($dim)                 # bWidth
            $bw.Write($dim)                 # bHeight
            $bw.Write([byte]0)              # bColorCount
            $bw.Write([byte]0)              # bReserved
            $bw.Write([uint16]1)            # wPlanes
            $bw.Write([uint16]32)           # wBitCount
            $bw.Write([uint32]$f.Data.Length)
            $bw.Write([uint32]$offset)
            $offset += $f.Data.Length
        }
        foreach ($f in $frames) {
            $bw.Write([byte[]]$f.Data)
        }
    } finally {
        $bw.Dispose()
        $fs.Dispose()
    }
}

try {
    # A small slot on a HiDPI screen can need more pixels than a regular slot at 1x.
    # Keep separate resource groups; Explorer's default group also gets flat 16/24/32 fallbacks.
    $winSizes = @(16, 24, 32, 48, 64, 128, 256)
    $smallSizes = @(16, 20, 24, 32, 40, 48, 64)
    foreach ($variant in @("light", "dark")) {
        $small = Join-Path $srcDir "keepassz-small-$variant.svg"
        $svg = Join-Path $srcDir "keepassz-$variant.svg"
        $smallPngs = @()
        foreach ($sz in $smallSizes) {
            $p = Join-Path $tmpDir "small-$variant-$sz.png"
            Render-SvgToPng -SvgPath $small -Size $sz -OutPng $p
            $smallPngs += $p
        }
        Write-IcoFile -PngPaths $smallPngs -Sizes $smallSizes -OutIco (Join-Path $winDir "keepassz-small-$variant.ico")
        $pngs = @()
        foreach ($sz in $winSizes) {
            if ($sz -le 32) {
                $pngs += (Join-Path $tmpDir "small-$variant-$sz.png")
            } else {
                $p = Join-Path $tmpDir "win-$variant-$sz.png"
                Render-SvgToPng -SvgPath $svg -Size $sz -OutPng $p
                $pngs += $p
            }
        }
        Write-IcoFile -PngPaths $pngs -Sizes $winSizes -OutIco (Join-Path $winDir "keepassz-$variant.ico")
    }

    # Linux hicolor (canonical Light SVG + raster PNGs 16..512)
    $scalableDir = Join-Path $linDir "scalable\apps"
    New-Item -ItemType Directory -Force -Path $scalableDir | Out-Null
    Copy-Item (Join-Path $srcDir "keepassz-light.svg") (Join-Path $scalableDir "org.keepassz.KeePassZ.svg") -Force
    foreach ($sz in @(16, 24, 32)) {
        foreach ($scale in @(1, 2)) {
            $slot = "${sz}x${sz}"
            if ($scale -eq 2) { $slot += "@2" }
            $dir = Join-Path $linDir "$slot\apps"
            New-Item -ItemType Directory -Force -Path $dir | Out-Null
            Copy-Item (Join-Path $tmpDir "small-light-$($sz * $scale).png") (Join-Path $dir "org.keepassz.KeePassZ.png") -Force
        }
    }
    foreach ($sz in @(48, 64, 128, 256, 512)) {
        $outPng = Join-Path $linDir "${sz}x${sz}\apps\org.keepassz.KeePassZ.png"
        Render-SvgToPng -SvgPath (Join-Path $srcDir "keepassz-light.svg") -Size $sz -OutPng $outPng
    }

    # macOS 1024px renders (Light, Dark, Tinted)
    foreach ($variant in @("light", "dark", "tinted")) {
        $svg = Join-Path $srcDir "keepassz-macos-$variant.svg"
        $outPng = Join-Path $macDir "keepassz-$variant-1024.png"
        Render-SvgToPng -SvgPath $svg -Size 1024 -OutPng $outPng
        Write-Host "[icons] Wrote $outPng"
    }

    foreach ($variant in @("light", "dark")) {
        $svg = Join-Path $srcDir "keepassz-macos-small-$variant.svg"
        Render-SvgToPng -SvgPath $svg -Size 64 -OutPng (Join-Path $macDir "keepassz-small-$variant-64.png")
    }

    # Sanity check transparency & non-empty content
    $checkLight = New-Object System.Drawing.Bitmap((Join-Path $linDir "256x256\apps\org.keepassz.KeePassZ.png"))
    $checkDark  = New-Object System.Drawing.Bitmap((Join-Path $tmpDir "win-dark-256.png"))
    try {
        Write-Host "[verify] Light 256px: Corner(0,0)=$($checkLight.GetPixel(0,0)) Body(70,164)=$($checkLight.GetPixel(70,164)) Keyhole(128,164)=$($checkLight.GetPixel(128,164))"
        Write-Host "[verify] Dark  256px: Corner(0,0)=$($checkDark.GetPixel(0,0)) Body(70,164)=$($checkDark.GetPixel(70,164)) Keyhole(128,164)=$($checkDark.GetPixel(128,164))"
        if ($checkLight.GetPixel(0,0).A -ne 0 -or $checkDark.GetPixel(0,0).A -ne 0) {
            throw "Corner pixel is not transparent!"
        }
        foreach ($image in @($checkLight, $checkDark)) {
            $well = $image.GetPixel(128,164)
            if ($well.A -lt 250 -or $well.G -ge $image.GetPixel(70,164).G) {
                throw "The color icon should have a solid, recessed keyhole!"
            }
        }
        if ($checkLight.GetPixel(70,164).A -lt 250 -or $checkDark.GetPixel(70,164).A -lt 250) {
            throw "Lock body pixel is unexpectedly transparent!"
        }
    } finally {
        $checkLight.Dispose()
        $checkDark.Dispose()
    }
    # The extension and website ship standalone copies outside the desktop asset tree.
    $extension = Join-Path $repoRoot "extension\public\icons"
    $web = Join-Path $repoRoot "website\public\assets"
    foreach ($variant in @("light", "dark")) {
        $svg = Join-Path $srcDir "keepassz-$variant.svg"
        Copy-Item $svg (Join-Path $extension "logo-$variant.svg") -Force
        $small = Join-Path $srcDir "keepassz-small-$variant.svg"
        Copy-Item $small (Join-Path $extension "logo-small-$variant.svg") -Force
        Copy-Item $small (Join-Path $web "icon-$variant.svg") -Force
    }
    foreach ($sz in @(16, 32)) {
        Copy-Item (Join-Path $tmpDir "small-light-$sz.png") (Join-Path $extension "icon-$sz.png") -Force
    }
    foreach ($sz in @(48, 128)) {
        Copy-Item (Join-Path $linDir "${sz}x${sz}\apps\org.keepassz.KeePassZ.png") (Join-Path $extension "icon-$sz.png") -Force
    }
    Write-Host "[icons] All icon assets generated and verified successfully!"
} finally {
    if (Test-Path $tmpDir) { Remove-Item -Recurse -Force $tmpDir }
}
