# No elevation, third-party execution or signing credentials required.
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$starter = [Management.Automation.Language.Parser]::ParseFile((Join-Path $repo 'assets/activity-kit/Start-Bench.ps1'), [ref]$null, [ref]$null)
$walk = $starter.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Assert-SafeTree' }, $true)
. ([scriptblock]::Create($walk.Extent.Text))
$config = Join-Path $repo 'assets/activity-kit/config.ps1'
$ast = [Management.Automation.Language.Parser]::ParseFile($config, [ref]$null, [ref]$null)
$check = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Test-IntelPresentMon' }, $true)
. ([scriptblock]::Create($check.Extent.Text))
$root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$target = Join-Path $root 'safe'
$link = Join-Path $root 'link'
$file = Join-Path $root 'fixture.txt'
try {
    New-Item -ItemType Directory -Path $target | Out-Null
    Set-Content -LiteralPath $file -Value 'synthetic'
    foreach ($BenchPresentMonSha in '', ('0' * 64)) {
        if ((Test-IntelPresentMon $file).Ok) { throw 'Accepted unset or incorrect digest' }
    }
    $BenchPresentMonSha = (Get-FileHash -LiteralPath $file).Hash
    if ((Test-IntelPresentMon "$file.missing").Ok) { throw 'Accepted missing file' }
    if (-not (Test-IntelPresentMon $file).Ok) { throw 'Correct digest rejected' }
    Assert-SafeTree $root
    New-Item -ItemType Junction -Path $link -Target $target | Out-Null
    foreach ($path in $root, $link) {
        try { Assert-SafeTree $path; throw 'Accepted junction' }
        catch { if ($_.Exception.Message -notlike 'Refusing reparse point:*') { throw } }
    }
    '7 passed, 0 failed'
} finally {
    if ([IO.Directory]::Exists($link)) { [IO.Directory]::Delete($link) }
    if ([IO.File]::Exists($file)) { [IO.File]::Delete($file) }
    if ([IO.Directory]::Exists($target)) { [IO.Directory]::Delete($target) }
    if ([IO.Directory]::Exists($root)) { [IO.Directory]::Delete($root) }
}
