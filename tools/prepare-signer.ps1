$ErrorActionPreference = 'Stop'
$signerRoot = Join-Path $PSScriptRoot 'signer'
if (-not (Test-Path -LiteralPath (Join-Path $signerRoot 'package-lock.json') -PathType Leaf)) {
    throw 'The locked signer package-lock.json is missing.'
}
$npm = Get-Command npm -ErrorAction SilentlyContinue
if (-not $npm) { throw 'npm is needed to install the locked signer dependencies.' }
# Install exactly the locked dependency tree. This script never reads a signing key or password.
& $npm.Source ci --prefix $signerRoot --ignore-scripts --no-audit --no-fund
if ($LASTEXITCODE -ne 0) { throw 'Could not install the locked signer dependencies.' }
$signer = Join-Path $signerRoot 'node_modules\@tauri-apps\cli-win32-x64-msvc\cli.win32-x64-msvc.node'
$cli = Join-Path $signerRoot 'node_modules\@tauri-apps\cli'
foreach ($folder in $cli, (Split-Path $signer)) {
    if ((Get-Content -Raw -LiteralPath (Join-Path $folder 'package.json') | ConvertFrom-Json).version -cne '2.9.6') {
        throw 'The locked signer dependencies did not install the expected version.'
    }
}
if (-not (Test-Path -LiteralPath $signer -PathType Leaf)) { throw 'Native signer missing.' }
Write-Host 'Locked signer dependencies are ready.'
