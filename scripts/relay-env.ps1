# Shared environment setup for local SessionRelay builds on Windows.
# Dot-source this file and call Initialize-SessionRelayEnv.

function Initialize-SessionRelayEnv {
    $root = Split-Path -Parent $PSScriptRoot

    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    if (Test-Path -LiteralPath $cargoBin) {
        $env:Path = "$cargoBin;$env:Path"
    }

    $mingwBin = Join-Path $env:USERPROFILE 'Tools\mingw64\bin'
    if (Test-Path -LiteralPath $mingwBin) {
        $env:Path = "$mingwBin;$env:Path"
    }

    # Optional local Cargo mirror used during development in this workspace.
    $relayCargoHome = Join-Path $env:USERPROFILE '.cargo-relay'
    if ((Test-Path -LiteralPath (Join-Path $relayCargoHome 'config.toml')) -and -not $env:CARGO_HOME) {
        $env:CARGO_HOME = $relayCargoHome
    }

    # GNU windres / the GNU linker do not cope with non-ASCII build paths.
    # Keep the target directory in an ASCII location when the workspace path is not.
    if ($root -match '[^\x00-\x7F]') {
        if (-not $env:CARGO_TARGET_DIR) {
            $buildRoot = Join-Path $env:USERPROFILE 'AgentSessionBuild'
            if ($buildRoot -match '[^\x00-\x7F]') {
                throw 'Workspace path and user profile both contain non-ASCII characters. Set CARGO_TARGET_DIR to an ASCII path and retry.'
            }
            $env:CARGO_TARGET_DIR = Join-Path $buildRoot 'target'
        }
        if ($env:CARGO_TARGET_DIR -match '[^\x00-\x7F]') {
            throw 'CARGO_TARGET_DIR must be an ASCII path for the GNU Windows toolchain.'
        }
    }

    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw 'cargo was not found. Install Rust or add %USERPROFILE%\.cargo\bin to PATH.'
    }
    if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
        throw 'node was not found. Install Node.js 20 or newer.'
    }

    Set-Location -LiteralPath $root
}
