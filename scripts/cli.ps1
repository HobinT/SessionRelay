param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]] $CliArgs
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'relay-env.ps1')
Initialize-SessionRelayEnv

& cargo run --bin sessionrelay -- @CliArgs
exit $LASTEXITCODE
