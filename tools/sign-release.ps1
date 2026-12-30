param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [Parameter(Mandatory)][string]$KeyPath,
    [switch]$Beta
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$zip = Join-Path $root "out\Meridian-$Version-update-win-x64.zip"
$signer = Join-Path $PSScriptRoot 'signer\node_modules\@tauri-apps\cli-win32-x64-msvc\cli.win32-x64-msvc.node'
$cli = Join-Path $PSScriptRoot 'signer\node_modules\@tauri-apps\cli'
foreach ($folder in $cli, (Split-Path $signer)) {
    if ((Get-Content -Raw -LiteralPath (Join-Path $folder 'package.json') | ConvertFrom-Json).version -cne '2.9.6') {
        throw 'Install the locked signer dependencies first.'
    }
}
if (-not (Test-Path -LiteralPath $signer -PathType Leaf)) { throw 'Native signer missing.' }
if (Test-Path -LiteralPath "$zip.sig") { throw 'Move the old signature aside before signing.' }
if ([Console]::IsInputRedirected) { throw 'Use an interactive terminal for the signer password prompt.' }
Push-Location $root
try {
    Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY, Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
    Remove-Item Env:TAURI_PRIVATE_KEY, Env:TAURI_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
    $password = Read-Host 'Signing password (press Enter only for an unencrypted key)' -AsSecureString
    $buffer = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($password)
    try {
        $env:TAURI_PRIVATE_KEY_PASSWORD = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($buffer)
        & node (Join-Path $cli 'tauri.js') signer sign --private-key-path $KeyPath $zip
    } finally {
        Remove-Item Env:TAURI_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
        [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($buffer)
        $password.Dispose()
    }
    if ($LASTEXITCODE -ne 0) { throw 'Signing failed.' }
    & target\debug\examples\verify_update.exe $zip
    if ($LASTEXITCODE -ne 0) { throw 'Invalid update signature.' }
    $channel = if ($Beta) { @('--beta') } else { @() }
    python tools/package.py manifest @channel $zip "$zip.sig" out
    if ($LASTEXITCODE -ne 0) { throw 'Manifest generation failed.' }
} finally { Pop-Location }
