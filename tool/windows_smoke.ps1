# Opens MPaint Studio on Windows, lets it draw a test stroke and checks that
# it reported doing so. Used on GitHub's Windows machines, which have no
# graphics card, so the engine runs on Windows' software renderer (WARP).
param([string]$App = "mpaint-studio/build/windows/x64/runner/Release/mpaint_studio.exe", [int]$StartupBudgetMs = 20000)

$temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
$report = Join-Path $temp "smoke.txt"
Remove-Item $report -ErrorAction SilentlyContinue
$env:MPAINT_SMOKE_FILE = $report
$p = Start-Process -FilePath $App -PassThru
for ($i = 0; $i -lt 60 -and -not (Test-Path $report) -and -not $p.HasExited; $i++) { Start-Sleep -Seconds 2 }
Start-Sleep -Seconds 2
try {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save((Join-Path $temp "mpaint-studio-windows.png"))
} catch {
  Write-Host "No screenshot: $_"
}
if (-not (Test-Path $report)) {
  Write-Host "MPaint Studio did not report that it drew (exited: $($p.HasExited))"
  if (-not $p.HasExited) { Stop-Process $p -Force }
  exit 1
}
$line = Get-Content $report
Write-Host "MPaint Studio: $line"
$p.WaitForExit(20000) | Out-Null
if (-not $p.HasExited) { Stop-Process $p -Force }
if ($line -notlike "ok*") { exit 1 }
if ($line -match "startup_ms=(\d+)") {
  $startup = [int]$Matches[1]
  Write-Host "startup $startup ms (budget $StartupBudgetMs ms)"
  if ($startup -gt $StartupBudgetMs) { exit 1 }
}
