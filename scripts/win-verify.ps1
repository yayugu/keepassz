<#
.SYNOPSIS
    Sandboxed Windows build, launch, UI inspection, and screenshot verification helper for KeePassZ.

.DESCRIPTION
    Isolates APPDATA, LOCALAPPDATA, browser manifest/registry/named-pipe paths, and uses a synthetic KDBX4 fixture
    vault so GUI verification never touches real user vaults or browser settings.

    Key Windows details handled automatically:
      - Adds %USERPROFILE%\.cargo\bin to PATH if missing
      - Writes BOM-free UTF-8 JSON (PowerShell 5.1 Set-Content -Encoding UTF8 writes a BOM)
      - Finds GPUI windows via EnumWindows (Process.MainWindowHandle can be 0 on DirectComposition windows)
      - Uses PrintWindow(PW_RENDERFULLCONTENT) + DWMWA_EXTENDED_FRAME_BOUNDS crop (works on
        WS_EX_NOREDIRECTIONBITMAP windows even when CopyFromScreen / desktop DC is unavailable)
      - Drives input via direct HWND SendMessage/PostMessage (works without global SendKeys access)
      - Scales all hit-test and click coordinates by GetDpiForWindow(hwnd) / 96.0

.EXAMPLE
    .\scripts\win-verify.ps1 -Build -Theme both -Mode all

.EXAMPLE
    .\scripts\win-verify.ps1 -Theme dark -Mode quick -OutDir .dev\shots
#>
[CmdletBinding()]
param(
    [switch]$Build,
    [ValidateSet("light", "dark", "both")]
    [string]$Theme = "both",
    [ValidateSet("quick", "all")]
    [string]$Mode = "all",
    [string]$OutDir = "",
    [string]$SandboxDir = "",
    [switch]$KeepOpen,
    [int]$FixtureCount = 60,
    [string]$Password = "demo1234"
)

$ErrorActionPreference = "Stop"

# Ensure cargo/rustc are on PATH in non-interactive shells
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path $cargoBin) -and -not ($env:PATH -split ";" | Where-Object { $_ -eq $cargoBin })) {
    $env:PATH = "$cargoBin;$env:PATH"
}

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) {
    $OutDir = Join-Path $repoRoot ".dev\win-shots"
}
if (-not $SandboxDir) {
    $SandboxDir = Join-Path $env:TEMP "keepassz-win-sandbox"
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
New-Item -ItemType Directory -Force -Path $SandboxDir | Out-Null

# Helper to invoke native commands without PowerShell 5.1 turning stderr progress into fatal errors
function Invoke-Native {
    param([string]$Exe, [string[]]$Arguments)
    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & $Exe @Arguments
        if ($LASTEXITCODE -ne 0) {
            throw "Command failed with exit code ${LASTEXITCODE}: $Exe $($Arguments -join ' ')"
        }
    } finally {
        $ErrorActionPreference = $prev
    }
}

Push-Location $repoRoot
try {
    $fixturePath = Join-Path $SandboxDir "fixture.kdbx"
    if (-not (Test-Path $fixturePath)) {
        Write-Host "[win-verify] Generating synthetic fixture vault at $fixturePath ..."
        Invoke-Native "cargo" @("run", "-p", "keepassz-core", "--example", "gen_fixture", "--", $fixturePath, "$FixtureCount", $Password)
    }

    if ($Build -or -not (Test-Path (Join-Path $repoRoot "target\debug\keepassz.exe"))) {
        Write-Host "[win-verify] Building keepassz ..."
        Invoke-Native "cargo" @("build", "-p", "keepassz")
    }
} finally {
    Pop-Location
}

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

Add-Type @"
using System;
using System.Runtime.InteropServices;

public static class WinGuiHelper {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT {
        public int X;
        public int Y;
    }

    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool SetProcessDPIAware();

    [DllImport("shcore.dll")]
    public static extern int SetProcessDpiAwareness(int awareness);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool ClientToScreen(IntPtr hWnd, ref POINT lpPoint);

    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);

    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern IntPtr SendMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool IsZoomed(IntPtr hWnd);

    [DllImport("dwmapi.dll")]
    public static extern int DwmGetWindowAttribute(IntPtr hwnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);

    public const int DWMWA_EXTENDED_FRAME_BOUNDS = 9;
    public const int SW_RESTORE = 9;
    public const int SW_MAXIMIZE = 3;
    public const uint PW_RENDERFULLCONTENT = 0x00000002;
    public const uint WM_CLOSE = 0x0010;
    public const uint WM_NCHITTEST = 0x0084;
    public const uint WM_NCMOUSEMOVE = 0x00A0;
    public const uint WM_KEYDOWN = 0x0100;
    public const uint WM_KEYUP = 0x0101;
    public const uint WM_CHAR = 0x0102;
    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const int VK_RETURN = 0x0D;
    public const int VK_ESCAPE = 0x1B;

    public static void EnablePerMonitorDpi() {
        try { SetProcessDpiAwareness(2); } catch { try { SetProcessDPIAware(); } catch {} }
    }

    public static double GetScaleFactor(IntPtr hwnd) {
        try {
            uint dpi = GetDpiForWindow(hwnd);
            if (dpi > 0) return dpi / 96.0;
        } catch {}
        return 1.0;
    }

    public static RECT GetVisibleBounds(IntPtr hwnd) {
        RECT r;
        if (DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, out r, Marshal.SizeOf(typeof(RECT))) == 0) {
            return r;
        }
        GetWindowRect(hwnd, out r);
        return r;
    }

    public static IntPtr FindMainWindowForPid(int pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hwnd, lparam) => {
            uint wpid = 0;
            GetWindowThreadProcessId(hwnd, out wpid);
            if (wpid == (uint)pid && IsWindowVisible(hwnd)) {
                RECT r = GetVisibleBounds(hwnd);
                if ((r.Right - r.Left) > 100 && (r.Bottom - r.Top) > 100) {
                    found = hwnd;
                    return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF));
    }

    public static int HitTestClient(IntPtr hwnd, int clientX, int clientY) {
        // Update GPUI's internal mouse_hit_test at (clientX, clientY) first
        SendMessage(hwnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(clientX, clientY));
        System.Threading.Thread.Sleep(25);
        POINT pt = new POINT { X = clientX, Y = clientY };
        ClientToScreen(hwnd, ref pt);
        return SendMessage(hwnd, WM_NCHITTEST, IntPtr.Zero, MakeLParam(pt.X, pt.Y)).ToInt32();
    }

    public static void HoverClient(IntPtr hwnd, int clientX, int clientY) {
        SendMessage(hwnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(clientX, clientY));
        System.Threading.Thread.Sleep(60);
    }

    public static void ClickClient(IntPtr hwnd, int clientX, int clientY) {
        IntPtr lp = MakeLParam(clientX, clientY);
        SendMessage(hwnd, WM_MOUSEMOVE, IntPtr.Zero, lp);
        System.Threading.Thread.Sleep(40);
        SendMessage(hwnd, WM_LBUTTONDOWN, (IntPtr)1, lp);
        System.Threading.Thread.Sleep(40);
        SendMessage(hwnd, WM_LBUTTONUP, IntPtr.Zero, lp);
        System.Threading.Thread.Sleep(60);
    }

    public static void TypeText(IntPtr hwnd, string text) {
        foreach (char ch in text) {
            PostMessage(hwnd, WM_CHAR, (IntPtr)ch, IntPtr.Zero);
            System.Threading.Thread.Sleep(15);
        }
    }

    public static void PressKey(IntPtr hwnd, int vk) {
        PostMessage(hwnd, WM_KEYDOWN, (IntPtr)vk, IntPtr.Zero);
        System.Threading.Thread.Sleep(25);
        PostMessage(hwnd, WM_KEYUP, (IntPtr)vk, IntPtr.Zero);
        System.Threading.Thread.Sleep(40);
    }
}
"@

[WinGuiHelper]::EnablePerMonitorDpi()

function Save-WindowScreenshot {
    param(
        [IntPtr]$Hwnd,
        [string]$Path
    )
    Start-Sleep -Milliseconds 180

    $fullRect = New-Object WinGuiHelper+RECT
    [WinGuiHelper]::GetWindowRect($Hwnd, [ref]$fullRect) | Out-Null
    $visRect = [WinGuiHelper]::GetVisibleBounds($Hwnd)

    $fullW = $fullRect.Right - $fullRect.Left
    $fullH = $fullRect.Bottom - $fullRect.Top
    if ($fullW -le 0 -or $fullH -le 0) {
        throw "Invalid window bounds for screenshot: ${fullW}x${fullH}"
    }

    $fullBmp = New-Object System.Drawing.Bitmap($fullW, $fullH, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $gfx = [System.Drawing.Graphics]::FromImage($fullBmp)
    $printed = $false
    try {
        $hdc = $gfx.GetHdc()
        try {
            $printed = [WinGuiHelper]::PrintWindow($Hwnd, $hdc, [WinGuiHelper]::PW_RENDERFULLCONTENT)
        } finally {
            $gfx.ReleaseHdc($hdc)
        }
    } finally {
        $gfx.Dispose()
    }

    if (-not $printed) {
        $fullBmp.Dispose()
        throw "PrintWindow(PW_RENDERFULLCONTENT) failed for HWND $Hwnd"
    }

    # Crop invisible DWM resize shadow padding using DWMWA_EXTENDED_FRAME_BOUNDS
    $cropX = [Math]::Max(0, $visRect.Left - $fullRect.Left)
    $cropY = [Math]::Max(0, $visRect.Top - $fullRect.Top)
    $cropW = [Math]::Min($fullW - $cropX, $visRect.Right - $visRect.Left)
    $cropH = [Math]::Min($fullH - $cropY, $visRect.Bottom - $visRect.Top)

    if ($cropW -gt 0 -and $cropH -gt 0 -and ($cropX -gt 0 -or $cropY -gt 0 -or $cropW -ne $fullW -or $cropH -ne $fullH)) {
        $cropped = $fullBmp.Clone((New-Object System.Drawing.Rectangle($cropX, $cropY, $cropW, $cropH)), $fullBmp.PixelFormat)
        try {
            $cropped.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
        } finally {
            $cropped.Dispose()
            $fullBmp.Dispose()
        }
        Write-Host "[win-verify] Saved $Path (${cropW}x${cropH})"
    } else {
        try {
            $fullBmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
        } finally {
            $fullBmp.Dispose()
        }
        Write-Host "[win-verify] Saved $Path (${fullW}x${fullH})"
    }
}

function Wait-ForWindow {
    param([System.Diagnostics.Process]$Proc, [int]$TimeoutMs = 15000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if ($Proc.HasExited) {
            throw "keepassz.exe exited early with code $($Proc.ExitCode)"
        }
        $hwnd = [WinGuiHelper]::FindMainWindowForPid($Proc.Id)
        if ($hwnd -ne [IntPtr]::Zero) {
            return $hwnd
        }
        Start-Sleep -Milliseconds 150
    }
    throw "Timed out waiting for KeePassZ window"
}

function Assert-HitTest {
    param([string]$Label, [int]$Actual, [int]$Expected)
    $status = if ($Actual -eq $Expected) { "OK" } else { "MISMATCH" }
    Write-Host ("  [hit-test] {0,-22} = {1,2} (expected {2,2}) [{3}]" -f $Label, $Actual, $Expected, $status)
    if ($Actual -ne $Expected) {
        $script:HitTestFailures++
    }
}

$script:HitTestFailures = 0

function Run-ThemePass {
    param([bool]$DarkMode)

    $tag = if ($DarkMode) { "dark" } else { "light" }
    $appData = Join-Path $SandboxDir "appdata-$tag"
    $cfgDir = Join-Path $appData "keepassz"
    New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null

    $fixturePath = Join-Path $SandboxDir "fixture.kdbx"
    $cfg = @{
        recent_vaults = @($fixturePath)
        dark_mode = $DarkMode
        compact_density = $false
        clipboard_clear_secs = 30
        auto_lock_minutes = 15
        browser_integration = $false
        quick_unlock = $false
    } | ConvertTo-Json -Depth 4

    # Write BOM-free UTF-8 (PowerShell 5.1 Set-Content -Encoding UTF8 writes a BOM that breaks serde_json)
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText((Join-Path $cfgDir "config.json"), $cfg, $utf8NoBom)

    $exe = Join-Path $repoRoot "target\debug\keepassz.exe"
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $exe
    $psi.Arguments = "`"$fixturePath`""
    $psi.WorkingDirectory = $repoRoot
    $psi.UseShellExecute = $false
    $psi.EnvironmentVariables["APPDATA"] = $appData
    # Quick Unlock's saved master password (quick-unlock.json) lives under LOCALAPPDATA.
    $psi.EnvironmentVariables["LOCALAPPDATA"] = (Join-Path $SandboxDir "localappdata-$tag")
    $psi.EnvironmentVariables["KEEPASSZ_BROWSER_HOME"] = (Join-Path $SandboxDir "browser-home")
    $psi.EnvironmentVariables["KEEPASSZ_BROWSER_REG_PREFIX"] = "Software\KeePassZDevSandbox"
    $psi.EnvironmentVariables["KEEPASSZ_BROWSER_SOCKET"] = "\\.\pipe\keepassz-win-verify-$tag"
    $psi.EnvironmentVariables["KEEPASSZ_AUTH_MOCK"] = "off"

    Write-Host "[win-verify] Launching keepassz.exe ($tag) ..."
    $proc = [System.Diagnostics.Process]::Start($psi)
    $hwnd = [IntPtr]::Zero
    try {
        $hwnd = Wait-ForWindow -Proc $proc
        Start-Sleep -Milliseconds 700

        $winRect = [WinGuiHelper]::GetVisibleBounds($hwnd)
        $clientRect = New-Object WinGuiHelper+RECT
        [WinGuiHelper]::GetClientRect($hwnd, [ref]$clientRect) | Out-Null
        $origin = New-Object WinGuiHelper+POINT
        $origin.X = 0; $origin.Y = 0
        [WinGuiHelper]::ClientToScreen($hwnd, [ref]$origin) | Out-Null
        $scale = [WinGuiHelper]::GetScaleFactor($hwnd)
        $topChromePx = $origin.Y - $winRect.Top
        $cW = $clientRect.Right
        $yMid = [int](26 * $scale)

        Write-Host ("[win-verify] ($tag) Scale={0:0.##}x Visible=({1},{2})-({3},{4}) Client={5}x{6} TopOSChrome={7}px" -f `
            $scale, $winRect.Left, $winRect.Top, $winRect.Right, $winRect.Bottom, `
            $clientRect.Right, $clientRect.Bottom, $topChromePx)

        # 1. QuickUnlock screen
        Save-WindowScreenshot -Hwnd $hwnd -Path (Join-Path $OutDir "${tag}-01-quick-unlock.png")

        if ($Mode -eq "all") {
            Write-Host "[win-verify] ($tag) QuickUnlock hit-tests:"
            Assert-HitTest "quick.drag"   ([WinGuiHelper]::HitTestClient($hwnd, [int](260 * $scale), $yMid)) 2
            Assert-HitTest "quick.min"    ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](115 * $scale), $yMid)) 8
            Assert-HitTest "quick.max"    ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](69 * $scale), $yMid)) 9
            Assert-HitTest "quick.close"  ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](23 * $scale), $yMid)) 20

            # 2. Setup screen (click "Other Vault..." button)
            [WinGuiHelper]::ClickClient($hwnd, $cW - [int](235 * $scale), $yMid)
            Start-Sleep -Milliseconds 350
            Save-WindowScreenshot -Hwnd $hwnd -Path (Join-Path $OutDir "${tag}-02-setup.png")

            # Click "Back to Unlock"
            [WinGuiHelper]::ClickClient($hwnd, [int](75 * $scale), $yMid)
            Start-Sleep -Milliseconds 350

            # 3. Unlock into Workspace
            [WinGuiHelper]::TypeText($hwnd, $Password)
            Start-Sleep -Milliseconds 120
            [WinGuiHelper]::PressKey($hwnd, [WinGuiHelper]::VK_RETURN)
            Start-Sleep -Milliseconds 1400
            # Park cursor away from hoverable buttons before clean capture
            [WinGuiHelper]::HoverClient($hwnd, [int](600 * $scale), [int](380 * $scale))
            Save-WindowScreenshot -Hwnd $hwnd -Path (Join-Path $OutDir "${tag}-03-workspace.png")

            Write-Host "[win-verify] ($tag) Workspace hit-tests:"
            Assert-HitTest "ws.sidebar_drag" ([WinGuiHelper]::HitTestClient($hwnd, [int](100 * $scale), $yMid)) 2
            Assert-HitTest "ws.search_input" ([WinGuiHelper]::HitTestClient($hwnd, [int](340 * $scale), $yMid)) 1
            Assert-HitTest "ws.top_spacer"   ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](320 * $scale), $yMid)) 2
            Assert-HitTest "ws.new_item_btn" ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](195 * $scale), $yMid)) 1
            Assert-HitTest "ws.min"          ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](115 * $scale), $yMid)) 8
            Assert-HitTest "ws.max"          ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](69 * $scale), $yMid)) 9
            Assert-HitTest "ws.close"        ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](23 * $scale), $yMid)) 20

            # Capture close button red hover state
            [WinGuiHelper]::HoverClient($hwnd, $cW - [int](23 * $scale), $yMid)
            Save-WindowScreenshot -Hwnd $hwnd -Path (Join-Path $OutDir "${tag}-03b-close-hover.png")

            # 4. Settings screen: open sidebar ⋮ menu (x~205, y~26), then click "Settings..." (~x=120, y=195)
            [WinGuiHelper]::ClickClient($hwnd, [int](204 * $scale), $yMid)
            Start-Sleep -Milliseconds 260
            [WinGuiHelper]::ClickClient($hwnd, [int](110 * $scale), [int](192 * $scale))
            Start-Sleep -Milliseconds 400
            [WinGuiHelper]::HoverClient($hwnd, [int](600 * $scale), [int](380 * $scale))
            Save-WindowScreenshot -Hwnd $hwnd -Path (Join-Path $OutDir "${tag}-04-settings.png")

            Write-Host "[win-verify] ($tag) Settings hit-tests:"
            Assert-HitTest "settings.back"  ([WinGuiHelper]::HitTestClient($hwnd, [int](70 * $scale), $yMid)) 1
            Assert-HitTest "settings.drag"  ([WinGuiHelper]::HitTestClient($hwnd, [int](450 * $scale), $yMid)) 2
            Assert-HitTest "settings.close" ([WinGuiHelper]::HitTestClient($hwnd, $cW - [int](23 * $scale), $yMid)) 20

            # Return to Workspace (Escape) and verify Maximized state
            [WinGuiHelper]::PressKey($hwnd, [WinGuiHelper]::VK_ESCAPE)
            Start-Sleep -Milliseconds 350
            [WinGuiHelper]::ShowWindow($hwnd, [WinGuiHelper]::SW_MAXIMIZE) | Out-Null
            Start-Sleep -Milliseconds 500
            $isZoomed = [WinGuiHelper]::IsZoomed($hwnd)
            Write-Host "[win-verify] ($tag) Maximized=$isZoomed"
            Save-WindowScreenshot -Hwnd $hwnd -Path (Join-Path $OutDir "${tag}-05-workspace-maximized.png")

            [WinGuiHelper]::ShowWindow($hwnd, [WinGuiHelper]::SW_RESTORE) | Out-Null
            Start-Sleep -Milliseconds 250
        }
    } finally {
        if (-not $KeepOpen -and -not $proc.HasExited) {
            $closeHwnd = if ($hwnd -ne [IntPtr]::Zero) { $hwnd } else { [WinGuiHelper]::FindMainWindowForPid($proc.Id) }
            if ($closeHwnd -and $closeHwnd -ne [IntPtr]::Zero) {
                [WinGuiHelper]::SendMessage($closeHwnd, [WinGuiHelper]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
            }
            if (-not $proc.WaitForExit(3000)) {
                $proc.Kill()
            }
        }
    }
}

$themes = switch ($Theme) {
    "light" { @($false) }
    "dark"  { @($true) }
    "both"  { @($true, $false) }
}

foreach ($dark in $themes) {
    Run-ThemePass -DarkMode $dark
}

if ($script:HitTestFailures -gt 0) {
    throw "Hit-test verification failed with $($script:HitTestFailures) mismatch(es)."
}
Write-Host "[win-verify] All checks and captures succeeded!"
