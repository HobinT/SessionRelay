param(
    [switch] $RustOnly,
    [switch] $UiOnly
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'relay-env.ps1')
Initialize-SessionRelayEnv
$root = Split-Path -Parent $PSScriptRoot

if (-not $UiOnly) {
    & cargo test --workspace --offline
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

if (-not $RustOnly) {
    Push-Location -LiteralPath $root
    try {
        & node (Join-Path $root 'scripts\build-ui.mjs')
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        foreach ($test in @('interaction-smoke.mjs', 'layout-smoke.mjs', 'native-smoke.mjs')) {
            & node (Join-Path $root "ui-demo\tests\$test")
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
    } finally {
        Pop-Location
    }
}
