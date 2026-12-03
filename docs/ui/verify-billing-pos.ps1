$ErrorActionPreference='Stop'
$env:CARGO_TARGET_DIR='D:\DzyBills-catalog-target'
$env:CARGO_INCREMENTAL='0'
$env:CARGO_PROFILE_DEV_DEBUG='0'
$env:CARGO_PROFILE_TEST_DEBUG='0'
$env:TMP='D:\DzyBills-temp'
$env:TEMP='D:\DzyBills-temp'
New-Item -ItemType Directory -Force $env:TEMP | Out-Null
$project=Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Set-Location $project
$logs=Join-Path $PSScriptRoot 'billing-pos-gates'
New-Item -ItemType Directory -Force $logs | Out-Null
$run=[ordered]@{
 startedAt=(Get-Date -Format o)
 target=$env:CARGO_TARGET_DIR
 incremental=$env:CARGO_INCREMENTAL
 devDebug=$env:CARGO_PROFILE_DEV_DEBUG
 testDebug=$env:CARGO_PROFILE_TEST_DEBUG
 temp=$env:TEMP
 jobs=1
 sources=@('apps\desktop\ui\main.slint','apps\desktop\src\main.rs','apps\desktop\src\ui_support.rs') | ForEach-Object { [pscustomobject]@{path=$_;sha256=(Get-FileHash (Join-Path $project $_) -Algorithm SHA256).Hash} }
}
$run | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $logs 'run.json')
$gates=@(
 @{name='fmt';arguments=@('fmt','--all','--','--check')},
 @{name='check';arguments=@('check','--workspace','--offline','-j1')},
 @{name='test';arguments=@('test','--workspace','--offline','-j1')},
 @{name='clippy-domain-storage';arguments=@('clippy','-p','dzybills-domain','-p','dzybills-storage','--all-targets','--offline','-j1','--','-D','warnings')},
 @{name='clippy-cloud';arguments=@('clippy','-p','dzybills-cloud','--all-targets','--offline','-j1','--','-D','warnings')},
 @{name='clippy-bridge';arguments=@('clippy','-p','dzybills-bridge','--all-targets','--offline','-j1','--','-D','warnings')},
 @{name='build-desktop';arguments=@('build','-p','dzybills-desktop','--offline','-j1')}
)
$results=New-Object 'System.Collections.Generic.List[object]'
foreach ($gate in $gates) {
 $started=Get-Date
 $stdout=Join-Path $logs ($gate.name+'.stdout.txt')
 $stderr=Join-Path $logs ($gate.name+'.stderr.txt')
 $process=Start-Process -FilePath 'cargo.exe' -ArgumentList $gate.arguments -NoNewWindow -Wait -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
 $result=[pscustomobject]@{gate=$gate.name;command=('cargo '+($gate.arguments -join ' '));exit=$process.ExitCode;seconds=[math]::Round(((Get-Date)-$started).TotalSeconds,2);target=$env:CARGO_TARGET_DIR;startedAt=$started.ToString('o');finishedAt=(Get-Date -Format o)}
 $results.Add($result)
 $results | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $logs 'results.json')
 $result | ConvertTo-Json -Compress
 if ($process.ExitCode -ne 0) { Get-Content $stdout -Tail 25; Get-Content $stderr -Tail 50 }
}
Get-Content (Join-Path $logs 'test.stdout.txt') | Where-Object { $_ -like 'test result:*' } | Set-Content -Encoding UTF8 (Join-Path $logs 'test-counts.txt')
$run['finishedAt']=Get-Date -Format o
$run | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $logs 'run.json')
if (@($results | Where-Object { $_.exit -ne 0 }).Count -gt 0) { exit 1 }
exit 0
