<#
.SYNOPSIS
    Regenerates the README screenshots from the committed demo fixtures.

.DESCRIPTION
    The screenshots in docs/examples/ went stale twice because reproducing them
    meant reconstructing the demo folder from what was visible in the images.
    The fixtures are committed now, and this drives them, so a refresh is a rerun
    rather than an archaeology exercise.

    The viewer keeps its state in %LOCALAPPDATA%\ArtifactViewer\, shared by every
    instance -- so this backs up settings.json, closed-tabs.json and
    pinned-tabs.json, substitutes its own, and restores them in a finally block.
    It also points the team folder at an empty directory for the duration, or a
    colleague's artifacts would appear in the published images.

    Run it from anywhere; paths are resolved from the script's own location.

.NOTES
    Screenshots go to docs/examples/. Review them before committing: this
    automates the capture, not the judgement about whether it looks right.
#>
[CmdletBinding()]
param(
    # Defaults to the Debug build beside this repo.
    [string]$Exe,
    # Keep the fixture folder and the app open afterwards, to poke at it.
    [switch]$KeepOpen
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms

Add-Type @"
using System;
using System.Runtime.InteropServices;
public class Shot {
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(
        IntPtr h, int attr, out RECT value, int size);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }

    // GetWindowRect includes an invisible resize border -- roughly 8px of desktop
    // on each side that shows whatever window happens to be behind. Published
    // screenshots pick that up as bleed down the edges. The DWM's extended frame
    // bounds are the actual painted rectangle.
    public const int ExtendedFrameBounds = 9;
    public static RECT VisibleBounds(IntPtr h) {
        RECT r;
        if (DwmGetWindowAttribute(h, ExtendedFrameBounds, out r, Marshal.SizeOf(typeof(RECT))) == 0)
            return r;
        GetWindowRect(h, out r);   // pre-Vista fallback; never taken in practice
        return r;
    }
}
"@

$repo     = Split-Path $PSScriptRoot -Parent
$fixtures = Join-Path $repo 'docs\examples\fixtures'
$outDir   = Join-Path $repo 'docs\examples'
if (-not $Exe) { $Exe = Join-Path $repo 'bin\Debug\net10.0-windows\ArtifactViewer.exe' }
if (-not (Test-Path $Exe)) { throw "Build first: no exe at $Exe" }

$state    = Join-Path $env:LOCALAPPDATA 'ArtifactViewer'
$stage    = Join-Path ([System.IO.Path]::GetTempPath()) "av-shots-$PID"
$watch    = Join-Path $stage 'watch'
$emptyDir = Join-Path $stage 'no-team'
$backup   = Join-Path $stage 'state-backup'
$stateFiles = 'settings.json', 'closed-tabs.json', 'pinned-tabs.json'

# The demo folder, oldest first -- tab order is by last-write time
$order = @(
    'integration-test.md'
    'artifact-viewer-readme.md'
    'caching-comparison.md'
    'test-timings.html'
    'request-flow.md'
    'api-response.json'
)

function Get-Element($win, $id) {
    $win.FindFirst([System.Windows.Automation.TreeScope]::Descendants,
        (New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $id)))
}

function Invoke-ViewerCommand($text, $waitSeconds = 4) {
    $result = Join-Path $state 'command-result.txt'
    Remove-Item $result -Force -ErrorAction SilentlyContinue
    $text | Out-File -Encoding utf8 -NoNewline (Join-Path $state 'command.txt')
    Start-Sleep -Seconds $waitSeconds
    if (Test-Path $result) { (Get-Content $result -Raw | ConvertFrom-Json).status } else { 'no-result' }
}

function Save-WindowShot($handle, $path) {
    $r = [Shot]::VisibleBounds($handle)
    $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($r.Left, $r.Top, 0, 0, (New-Object System.Drawing.Size($w, $h)))
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Host "  wrote $(Split-Path $path -Leaf)"
}

$restored = $false
try {
    Get-Process -Name ArtifactViewer -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 1000

    New-Item -ItemType Directory -Force $watch, $emptyDir, $backup | Out-Null

    # --- Preserve the real state before substituting our own -------------------
    foreach ($f in $stateFiles) {
        $src = Join-Path $state $f
        if (Test-Path $src) { Copy-Item $src (Join-Path $backup $f) -Force }
    }

    # Stage the fixtures with increasing timestamps so the tab order is stable
    $stamp = (Get-Date).AddMinutes(-30)
    foreach ($name in $order) {
        $dst = Join-Path $watch $name
        Copy-Item (Join-Path $fixtures $name) $dst -Force
        (Get-Item $dst).LastWriteTime = $stamp
        $stamp = $stamp.AddMinutes(3)
    }

    # A greyed, closed doc is part of what sidebar.png is meant to show
    @{ (Join-Path $watch 'integration-test.md') = (Get-Date).AddYears(1) } |
        ConvertTo-Json | Set-Content (Join-Path $state 'closed-tabs.json') -Encoding utf8
    '[]' | Set-Content (Join-Path $state 'pinned-tabs.json') -Encoding utf8

    # No team row, no colleague's filenames in a published screenshot
    $settings = @{ watchDir = $watch; teamDir = $emptyDir; seeded = 'true'; checkForUpdates = 'false' }
    $settings | ConvertTo-Json | Set-Content (Join-Path $state 'settings.json') -Encoding utf8

    Write-Host "Launching $Exe"
    $proc = Start-Process -FilePath $Exe -ArgumentList "`"$watch`"" -PassThru
    Start-Sleep -Seconds 8

    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $win = $null
    for ($i = 0; $i -lt 20 -and -not $win; $i++) {
        $win = $root.FindFirst([System.Windows.Automation.TreeScope]::Children,
            (New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $proc.Id)))
        if (-not $win) { Start-Sleep -Milliseconds 500 }
    }
    if (-not $win) { throw 'the viewer window never appeared' }
    $handle = [IntPtr]$win.Current.NativeWindowHandle

    # Raise through the app's own command: SetForegroundWindow loses to the
    # foreground lock when the caller isn't the active process.
    [void](Invoke-ViewerCommand 'focus' 3)

    $sidebar = Get-Element $win 'BtnSidebar'
    $toggle = $sidebar.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    if ($toggle.Current.ToggleState -ne [System.Windows.Automation.ToggleState]::On) { $toggle.Toggle() }
    Start-Sleep -Milliseconds 800

    # --- 1. sidebar.png -------------------------------------------------------
    # Sidebar running full height beside the tab strip, a greyed closed doc, and
    # the hover delete button -- which needs a real cursor over a real row.
    Write-Host 'Capturing sidebar…'
    [void](Invoke-ViewerCommand 'show artifact-viewer-readme.md' 4)
    $list = Get-Element $win 'SideList'
    $rows = $list.FindAll([System.Windows.Automation.TreeScope]::Children,
        (New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::ListItem)))
    if ($rows.Count -ge 2) {
        $rect = $rows[1].Current.BoundingRectangle
        [void][Shot]::SetCursorPos([int]($rect.X + $rect.Width - 30), [int]($rect.Y + $rect.Height / 2))
    }
    Start-Sleep -Milliseconds 900
    Save-WindowShot $handle (Join-Path $outDir 'sidebar.png')

    # --- 2. example-search.png ------------------------------------------------
    # The headline feature: results with the matching line, and the document
    # opened on that line with every occurrence painted.
    Write-Host 'Capturing search…'
    $box = Get-Element $win 'SearchBox'
    $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('latency')
    Start-Sleep -Seconds 3
    $rows = $list.FindAll([System.Windows.Automation.TreeScope]::Children,
        (New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::ListItem)))
    foreach ($row in $rows) {
        $texts = $row.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            (New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
                [System.Windows.Automation.ControlType]::Text)))
        if ($texts.Count -gt 0 -and $texts[0].Current.Name -eq 'caching-comparison.md') {
            $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
            break
        }
    }
    Start-Sleep -Seconds 4
    [void][Shot]::SetCursorPos(0, 0)   # no stray hover highlight in this one
    Start-Sleep -Milliseconds 500
    Save-WindowShot $handle (Join-Path $outDir 'example-search.png')

    # --- 3. example-outline.png ----------------------------------------------
    # Render-only, matching example-sql.png: the outline is part of the page.
    Write-Host 'Capturing outline…'
    $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    Start-Sleep -Seconds 1
    if ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) { $toggle.Toggle() }
    Start-Sleep -Milliseconds 600
    [void](Invoke-ViewerCommand 'show caching-comparison.md' 4)
    [void](Invoke-ViewerCommand "capture $(Join-Path $outDir 'example-outline.png')" 6)
    Write-Host '  wrote example-outline.png'

    # --- 4. example-any-file.png ---------------------------------------------
    # A .json on the app's own dark page, highlighted -- the caption has claimed
    # this since v1.2.0 while the image still showed Chromium's white plain-text view.
    Write-Host 'Capturing any-file…'
    [void](Invoke-ViewerCommand 'show api-response.json' 4)
    [void](Invoke-ViewerCommand "capture $(Join-Path $outDir 'example-any-file.png')" 6)
    Write-Host '  wrote example-any-file.png'

    # --- 5. example-groups.png -----------------------------------------------
    # Last, because it rearranges the folder: three documents filed under one
    # group through the app's own move command, two SQL files written straight
    # into another, and the switcher showing the first group's tabs.
    Write-Host 'Capturing groups…'
    foreach ($name in 'caching-comparison.md', 'test-timings.html', 'request-flow.md') {
        [void](Invoke-ViewerCommand "move $name | api-latency" 2)
    }
    $warehouse = Join-Path $watch 'warehouse'
    New-Item -ItemType Directory -Force $warehouse | Out-Null
    $stamp = (Get-Date).AddMinutes(-40)
    foreach ($name in 'warehouse-procs.sql', 'warehouse-reports.sql') {
        $dst = Join-Path $warehouse $name
        Copy-Item (Join-Path $fixtures $name) $dst -Force
        (Get-Item $dst).LastWriteTime = $stamp
        $stamp = $stamp.AddMinutes(3)
    }
    Start-Sleep -Seconds 3
    [void](Invoke-ViewerCommand 'group api-latency' 2)
    [void](Invoke-ViewerCommand 'show api-latency/caching-comparison.md' 4)
    if ($toggle.Current.ToggleState -ne [System.Windows.Automation.ToggleState]::On) { $toggle.Toggle() }
    Start-Sleep -Milliseconds 800
    [void](Invoke-ViewerCommand 'focus' 2)
    [void][Shot]::SetCursorPos(0, 0)
    Start-Sleep -Milliseconds 500
    Save-WindowShot $handle (Join-Path $outDir 'example-groups.png')

    if (-not $KeepOpen) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 800
    } else {
        Write-Host "Left running: pid $($proc.Id), watching $watch"
    }
}
finally {
    # Restore the real state even if a capture threw, or the next launch of the
    # viewer comes up pointing at a temp folder that no longer exists.
    if (Test-Path $backup) {
        if (-not $KeepOpen) {
            Get-Process -Name ArtifactViewer -ErrorAction SilentlyContinue | Stop-Process -Force
            Start-Sleep -Milliseconds 600
        }
        foreach ($f in $stateFiles) {
            $saved = Join-Path $backup $f
            if (Test-Path $saved) { Copy-Item $saved (Join-Path $state $f) -Force }
            else { Remove-Item (Join-Path $state $f) -Force -ErrorAction SilentlyContinue }
        }
        $restored = $true
        Write-Host 'Restored settings.json, closed-tabs.json, pinned-tabs.json'
    }
    if (-not $KeepOpen -and (Test-Path $stage)) {
        Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
    if (-not $restored) { Write-Warning "State was NOT restored; check $backup" }
}

Write-Host ''
Write-Host 'Done. Review docs/examples/*.png before committing.'
