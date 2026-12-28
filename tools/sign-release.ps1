param(
  [Parameter(Mandatory)][string]$Version,
  [string]$KeyPath = $env:TAURI_SIGNING_KEY_PATH
)

if (-not $KeyPath) { throw "Give -KeyPath, or set TAURI_SIGNING_KEY_PATH to the path of the signing key." }

$zip = "out\Meridian-$Version-update-win-x64.zip"
$sig = "$zip.sig"

Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue

npx --yes @tauri-apps/cli@2 signer sign --private-key-path "$KeyPath" --password= --app-version $Version $zip
if ($LASTEXITCODE -ne 0) { throw "Tauri signer failed with exit code $LASTEXITCODE." }

python tools/package.py manifest $zip $sig out
