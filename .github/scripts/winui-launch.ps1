# Shows that the staged WinUI runtime is all a program needs, and that a
# program with a part of it missing says which:
#
#   winui-launch.ps1 <folder with aluminium-winui-launch.exe and its runtime> <folder of its own>
#
# The program is run from a new folder with only the files the stage lists,
# while the firewall lets nothing out and no Windows App Runtime is installed.
# Changes the firewall, and removes an installed runtime for good: for a CI
# runner that is thrown away, not for anyone's computer.
#
# -RuntimeMayStay goes on with an installed runtime, and says so: the arm64
# image's App Installer needs it, and Windows does not let go of that.
param([Parameter(Mandatory)][string]$Built, [Parameter(Mandatory)][string]$Own,
  [switch]$RuntimeMayStay)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'for a CI runner only' }

$name = 'aluminium-winui-launch.exe'
$os = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
"Windows: $($os.ProductName), build $($os.CurrentBuildNumber).$($os.UBR), $env:PROCESSOR_ARCHITECTURE"

# With the runtime installed, something missing beside the program might go
# unnoticed. Installed means registered for a user: the image also has the
# files of packages that nobody has ("Staged"), and Windows loads none of
# those. Windows' own copy for its own parts (CBS) is no program's to use.
# The program itself fails if a module is from there or anywhere else.
function Installed {
  @(Get-AppxPackage -AllUsers -Name '*WindowsAppRuntime*' |
    Where-Object { $_.PackageUserInformation.InstallState -contains 'Installed' })
}
foreach ($package in Installed | Where-Object { $_.Name -notlike '*.CBS.*' }) {
  if ($RuntimeMayStay) { continue }
  Remove-AppxPackage -AllUsers $package.PackageFullName
  "removed $($package.PackageFullName)"
}
$now = Installed
"Windows App Runtime packages installed: $($now.Count)"
$now | ForEach-Object { "  $($_.PackageFullName)$(if ($_.Name -like '*.CBS.*') { ": Windows' own" })" }
if ($now | Where-Object { $_.Name -notlike '*.CBS.*' }) {
  if (-not $RuntimeMayStay) { throw 'still installed: not a computer without the runtime' }
  '  THE RUNTIME IS INSTALLED: what follows does not show a computer without it'
}

# All of this script's files, deleted at the end, whatever that is.
$work = Join-Path (New-Item -ItemType Directory -Force $Own).FullName 'launch'
$clean = Join-Path $work 'app'
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
try {
  New-Item -ItemType Directory $clean | Out-Null
  $list = @(Get-Content (Join-Path $Built 'winui-files.txt') | Where-Object { $_ -notlike '#*' })
  foreach ($file in $list + $name) {
    $to = Join-Path $clean $file
    New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
    Copy-Item (Join-Path $Built $file) $to
  }
  $files = Get-ChildItem -Recurse -File $clean
  "The folder: $($files.Count) files, $(($files | Measure-Object Length -Sum).Sum) bytes, with the program"

  function Launch([int]$Expected, [string]$Says, [string[]]$With = @()) {
    # Through a file: an error line would end this script.
    $log = Join-Path $work 'launch.log'
    $arguments = if ($With) { @{ ArgumentList = $With } } else { @{} }
    $run = Start-Process (Join-Path $clean $name) @arguments -PassThru -NoNewWindow `
      -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $null = $run.Handle # or ExitCode stays empty
    if (-not $run.WaitForExit(60000)) { $run.Kill(); throw 'still running after a minute' }
    $said = @(Get-Content $log) + @(Get-Content "$log.err")
    $said | ForEach-Object { "  $_" } | Out-Host
    "  exit code 0x{0:x}" -f $run.ExitCode | Out-Host
    if ($run.ExitCode -ne $Expected) { throw "expected exit code $Expected" }
    if (-not ($said -match [regex]::Escape($Says))) { throw "expected it to say: $Says" }
  }

  # All are files of Microsoft's as Microsoft signed them, whichever of its
  # packages they came from.
  $dlls = Get-ChildItem -Recurse -File $clean -Filter *.dll
  foreach ($dll in $dlls) {
    $signature = Get-AuthenticodeSignature $dll.FullName
    if ($signature.Status -ne 'Valid' -or
        $signature.SignerCertificate.Subject -notlike '*O=Microsoft Corporation,*') {
      throw "$($dll.Name): $($signature.Status), $($signature.SignerCertificate.Subject)"
    }
  }
  if ($dlls.Count -lt 20) { throw "only $($dlls.Count) DLLs" }
  "Signed by Microsoft, and valid: $($dlls.Count) DLLs"

  'A clean launch, without a network'
  $before = Get-NetFirewallProfile
  try {
    Set-NetFirewallProfile -All -Enabled True -DefaultOutboundAction Block
    curl.exe --silent --max-time 10 --output NUL https://api.nuget.org/v3/index.json
    if ($LASTEXITCODE -eq 0) { throw 'the network is still there' }
    "  the network is off: curl ends with $LASTEXITCODE"
    Launch 0 'the character that was typed is in the field'
  } finally {
    foreach ($p in $before) {
      Set-NetFirewallProfile -Name $p.Name -Enabled $p.Enabled -DefaultOutboundAction $p.DefaultOutboundAction
    }
  }

  foreach ($missing in 'Microsoft.UI.Xaml.Controls.dll', 'CoreMessagingXP.dll', 'resources.pri') {
    "Without $missing"
    $aside = Join-Path $work 'aside'
    Move-Item -Force (Join-Path $clean $missing) $aside
    Launch 3 "$missing is missing"
    Move-Item -Force $aside (Join-Path $clean $missing)
  }
  'With all of it again'
  Launch 0 'the character that was typed is in the field'
  # One text from resources.pri, one from the file of the language.
  'In German, and in English'
  Launch 0 'texts: ' 'de-DE', 'Anstieg', 'Aus'
  Launch 0 'texts: ' 'en-US', 'Increase', 'Off'
} finally {
  Remove-Item -Recurse -Force $work
}
# Everything that is wrong threw. Without this the step would end with the
# code of the last program: curl's, which had to fail.
exit 0
