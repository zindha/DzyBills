$ErrorActionPreference='Continue'
$env:CARGO_TARGET_DIR='D:\DzyBills-catalog-target'
$env:CARGO_INCREMENTAL='0'
$env:CARGO_PROFILE_DEV_DEBUG='0'
$env:CARGO_PROFILE_TEST_DEBUG='0'
$env:TMP='D:\DzyBills-temp'
$env:TEMP='D:\DzyBills-temp'
$root=Resolve-Path (Join-Path $PSScriptRoot '..\..')
$output=Join-Path $PSScriptRoot 'dashboard-print-gates'
New-Item -ItemType Directory -Force -Path $output | Out-Null
$sources=@('apps\desktop\src\main.rs','apps\desktop\src\ui_support.rs','apps\desktop\ui\main.slint')
$run=[ordered]@{startedAt=(Get-Date -Format o);target=$env:CARGO_TARGET_DIR;incremental=$env:CARGO_INCREMENTAL;devDebug=$env:CARGO_PROFILE_DEV_DEBUG;testDebug=$env:CARGO_PROFILE_TEST_DEBUG;temp=$env:TEMP;jobs=1;sources=@($sources | ForEach-Object { [pscustomobject]@{path=$_;sha256=(Get-FileHash (Join-Path $root $_) -Algorithm SHA256).Hash} })}
$run | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $output 'run.json')
$checks=@(
 @{Name='fmt';Args=@('fmt','--all','--','--check')},
 @{Name='check';Args=@('check','--workspace','--offline','-j1')},
 @{Name='test';Args=@('test','--workspace','--offline','-j1')},
 @{Name='clippy-domain-storage';Args=@('clippy','-p','dzybills-domain','-p','dzybills-storage','--all-targets','--offline','-j1','--','-D','warnings')},
 @{Name='clippy-cloud';Args=@('clippy','-p','dzybills-cloud','--all-targets','--offline','-j1','--','-D','warnings')},
 @{Name='clippy-bridge';Args=@('clippy','-p','dzybills-bridge','--all-targets','--offline','-j1','--','-D','warnings')},
 @{Name='desktop-build';Args=@('build','-p','dzybills-desktop','--offline','-j1')}
)
$results=New-Object 'System.Collections.Generic.List[object]'
$anyFailure=0
Push-Location $root
try {
 foreach ($check in $checks) {
  $started=Get-Date
  $arguments=$check.Args
  Write-Output "COMMAND: cargo $($arguments -join ' ')"
  & cargo @arguments 2>&1 | Tee-Object -FilePath (Join-Path $output ($check.Name+'.txt'))
  $code=$LASTEXITCODE
  $results.Add([pscustomobject]@{name=$check.Name;command=('cargo '+($arguments -join ' '));exit=$code;seconds=[math]::Round(((Get-Date)-$started).TotalSeconds,2)})
  $results | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $output 'results.json')
  Write-Output "EXIT: $code"
  if ($code -ne 0) { $anyFailure=1 }
 }
} finally { Pop-Location }
$run.finishedAt=Get-Date -Format o
$run.finalSources=@($sources | ForEach-Object { [pscustomobject]@{path=$_;sha256=(Get-FileHash (Join-Path $root $_) -Algorithm SHA256).Hash} })
$run | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $output 'run.json')
Select-String -Path (Join-Path $output 'test.txt') -Pattern 'Running |test result:' | ForEach-Object { $_.Line } | Set-Content -Encoding UTF8 (Join-Path $output 'test-counts.txt')
exit $anyFailure
