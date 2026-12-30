param(
    [switch] $DebugBuild,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]] $TauriArgs
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'relay-env.ps1')
Initialize-SessionRelayEnv
$root = Split-Path -Parent $PSScriptRoot

$tauri = Join-Path $root 'node_modules\.bin\tauri.cmd'
if (-not (Test-Path -LiteralPath $tauri)) {
    throw 'Tauri CLI not found. Run "npm.cmd install" in the project root first.'
}

& node (Join-Path $root 'scripts\build-ui.mjs')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$arguments = @()
if ($DebugBuild) { $arguments += '--debug' }
$arguments += $TauriArgs
& $tauri build @arguments
exit $LASTEXITCODE
