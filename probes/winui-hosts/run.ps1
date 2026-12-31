# On a CI runner only: every host with every route, each in a process of its
# own, and what came of it. Needs aluminium-winui-launch built with its
# runtime, and this probe's library.
param([Parameter(Mandatory)][string]$Built, [Parameter(Mandatory)][string]$Library,
  [Parameter(Mandatory)][string]$Pictures, [string[]]$Routes = @('none', 'context'))
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'for a CI runner only' }

"Windows App Runtime packages, and who has them:"
Get-AppxPackage -AllUsers -Name '*WindowsAppRuntime*' | ForEach-Object {
  "  $($_.PackageFullName): $($_.PackageUserInformation.InstallState -join ', ')"
}

# The runtime in a folder far from both hosts and from the library.
$runtime = Join-Path $env:RUNNER_TEMP 'somewhere else\runtime'
New-Item -ItemType Directory -Force $runtime, $Pictures | Out-Null
foreach ($file in Get-Content (Join-Path $Built 'winui-files.txt') | Where-Object { $_ -notlike '#*' }) {
  $to = Join-Path $runtime $file
  New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
  Copy-Item (Join-Path $Built $file) $to
}
$manifest = Get-ChildItem -Recurse (Join-Path $Built 'build') -Filter winui.manifest |
  Sort-Object LastWriteTime | Select-Object -Last 1
$text = Get-Content -Raw $manifest.FullName
[IO.File]::WriteAllText((Join-Path $runtime 'runtime.manifest'), $text)
# The same as an assembly: a manifest that asks for it, and its own, which has
# WinUI's part (every `<file>`) and the DLLs that no class names.
$parts = [regex]::Matches($text, '(?s)<(?<p>\w+:)?file\b[^>]*?(/>|>.*?</(\w+:)?file>)') | ForEach-Object Value
$named = [regex]::Matches(($parts -join "`n"), '\bname="([^"]+\.dll)"') | ForEach-Object { $_.Groups[1].Value }
$rest = Get-ChildItem $runtime -Filter *.dll | Where-Object { $named -notcontains $_.Name } |
  ForEach-Object { "<file name=`"$($_.Name)`"/>" }
"In the manifest: $($named.Count) DLLs with classes, $($rest.Count) without: $($rest -join ' ')"
"The first: $($parts[0].Substring(0, [Math]::Min(300, $parts[0].Length)))"
$identity = 'type="win32" name="Aluminium.WinUI" version="1.0.0.0" processorArchitecture="' +
  $(if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'amd64' }) + '"'
$head = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' + "`n" +
  '<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">' + "`n"
[IO.File]::WriteAllText((Join-Path $runtime 'program.manifest'),
  "$head<dependency><dependentAssembly><assemblyIdentity $identity/></dependentAssembly></dependency>`n</assembly>")
[IO.File]::WriteAllText((Join-Path $runtime 'Aluminium.WinUI.manifest'),
  "$head<assemblyIdentity $identity/>`n$($parts -join "`n")`n$($rest -join "`n")`n</assembly>")
"The runtime: $((Get-ChildItem -Recurse -File $runtime).Count) files in $runtime"

function Beside([string]$program) {
  (Get-ChildItem -File (Split-Path $program) |
    ForEach-Object { "$($_.Name) $($_.Length) $($_.LastWriteTimeUtc.Ticks)" }) -join "`n"
}

$env:PROBE_OUT = (Resolve-Path $Pictures).Path
$library = (Resolve-Path $Library).Path
$main = Join-Path $PSScriptRoot 'js\main.mjs'
$table = @()
$wrong = $false
foreach ($name in 'plain', 'node', 'bun') {
  $program = if ($name -eq 'plain') { Join-Path (Split-Path $library) 'examples\plain.exe' }
    else { (Get-Command $name -CommandType Application | Select-Object -First 1).Source }
  # npm's bun is a script; the program itself is asked for.
  if ($program -notlike '*.exe') { throw "$program is no program" }
  "$name is $program, signed: $((Get-AuthenticodeSignature $program).Status)"
  $before = Beside $program
  foreach ($route in $Routes) {
    "::group::$name, $route"
    $log = Join-Path $env:RUNNER_TEMP "$name-$route.log"
    $run = Start-Process $program -PassThru -NoNewWindow -ArgumentList (@(
      if ($name -ne 'plain') { "`"$main`"" }) + "`"$library`"", "`"$runtime`"", $route, '3') `
      -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $null = $run.Handle # or ExitCode stays empty
    $ended = $run.WaitForExit(120000)
    if (-not $ended) { $run.Kill(); $run.WaitForExit() }
    Get-Content $log, "$log.err"
    $code = if ($ended) { '0x{0:x}' -f $run.ExitCode } else { 'killed after 2 minutes' }
    "exit code $code"
    '::endgroup::'
    $table += "$name, ${route}: $code"
    if (($code -eq '0x0') -eq ($route -eq 'none')) { $wrong = $true }
  }
  if ((Beside $program) -ne $before) { throw "something was written beside $program" }
  "nothing was written beside $program"
}
$table
if ($wrong) { "not as hoped: see above" }
# What failed on purpose is not this step's code.
exit 0
