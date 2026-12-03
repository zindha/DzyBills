$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot -Parent
$output = Join-Path $root 'docs\ui'
New-Item -ItemType Directory -Force -Path $output | Out-Null
$log = Join-Path $output 'verification.txt'
"DzyBills UI verification | $(Get-Date -Format o) | $root" | Set-Content -Encoding UTF8 $log
function Report([string]$line) {
    Add-Content -Encoding UTF8 -Path $log -Value $line
    Write-Output $line
}
$checks = @(
    @{ Args = @('fmt','--all','--','--check') },
    @{ Args = @('check','--workspace','--offline') },
    @{ Args = @('test','--workspace','--offline') },
    @{ Args = @('clippy','-p','dzybills-domain','-p','dzybills-storage','--all-targets','--offline','--','-D','warnings') },
    @{ Args = @('clippy','-p','dzybills-cloud','--all-targets','--offline','--','-D','warnings') },
    @{ Args = @('build','-p','dzybills-desktop','--offline') }
)
Push-Location $root
try {
    foreach ($check in $checks) {
        $cargoArguments = $check.Args
        Report "COMMAND: cargo $($cargoArguments -join ' ')"
        & cargo @cargoArguments 2>&1 | ForEach-Object { Report "$_" }
        $code = $LASTEXITCODE
        Report "EXIT: $code"
        if ($code -ne 0) { exit $code }
    }
} finally { Pop-Location }
