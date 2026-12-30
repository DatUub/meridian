# The bench engine. Normally you start it with "2 - Run bench.cmd", which asks for your run code and calls this.
# Runs every line of queue.txt once per console, as <name>-ss (Series S) and <name>-sx (Series X).
# results\done.txt lists the finished runs, so a stopped bench picks up where it was. A file named STOP in this
# folder ends it between runs. Each finished run is packed into zips\<name>.zip (under 20 MB): send those.
# Line: name|play script|process|preload script or empty|mandatory (1/0)|world timeout s|data env|ray tracing kind
# Script paths may be relative to this folder. Ray tracing kinds: scripts\rt_profiles.ps1.
# Frame times need this started from an administrator PowerShell (or an account in "Performance Log Users"): the
# bench now refuses to run without it, because there would be no frame times at all.
# Don't use the PC while it runs: it presses keys in the game window and takes screenshots.
# -Code: the run code the actiVIty team gave you (AV-XXXX-XXXX). It is shown on the game window during every pass,
# so it is in every screenshot. Results without a code are not accepted for the site.
param(
    [string]$Code = '', [string]$Only = '',   # -Only: run just this name, e.g. -Only vicious
    [string]$SwitchesPath = '',               # preflight check/restore target (defaults to fair\switches.json); test hook
    [string]$PresentMonPath = ''              # PresentMon override, validated by the Intel check; test hook
)
# A program that reads this output through a pipe gets the paths of the ZIPs from it. Windows PowerShell writes a
# pipe in the PC's OEM code page, which turns the letters of a folder name that it does not have into "?".
if ([Console]::IsOutputRedirected) { try { [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false } catch {} }
$dir = $PSScriptRoot

# Rejects reparse points on a path and its parents; existing directories are checked recursively too.
function Assert-SafeTree([string]$Path, [switch]$ParentsOnly, [switch]$AllowMissing) {
    $full = [IO.Path]::GetFullPath($Path)
    for ($part = $full; $part; $part = [IO.Path]::GetDirectoryName($part)) {
        $attrs = $null
        try { $attrs = [IO.File]::GetAttributes($part) } catch [IO.FileNotFoundException] { } catch [IO.DirectoryNotFoundException] { }
        if ($null -ne $attrs) {
            if ($attrs -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing reparse point: $part" }
        } elseif (-not $AllowMissing) {
            throw "Path not found: $part"
        }
    }
    if ($ParentsOnly -or -not [IO.Directory]::Exists($full)) { return }
    foreach ($child in [IO.Directory]::EnumerateFileSystemEntries($full)) {
        $attrs = [IO.File]::GetAttributes($child)
        if ($attrs -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing reparse point: $child" }
        if ($attrs -band [IO.FileAttributes]::Directory) { Assert-SafeTree $child }
    }
}

function Get-SafeElevatedPath([string]$Name, [string]$Value, [string]$Kind) {
    if ([string]::IsNullOrWhiteSpace($Value)) { throw "$Name is empty." }
    if ($Value.IndexOfAny([char[]]@([char]0, [char]10, [char]13)) -ge 0) { throw "$Name contains an invalid character." }
    if (-not [IO.Path]::IsPathRooted($Value)) { throw "$Name must be an absolute path." }
    $full = [IO.Path]::GetFullPath($Value)
    if ($Kind -eq 'dir' -and -not [IO.Directory]::Exists($full)) { throw "$Name does not name an existing folder." }
    if ($Kind -eq 'file' -and -not [IO.File]::Exists($full)) { throw "$Name does not name an existing file." }
    Assert-SafeTree $full -ParentsOnly
    return $full
}

# Checks fair\switches.json: non-empty (48 entries), every entry a string name/value, FRAME_RATE '60', UPSCALER 'off',
# and resolution with series-s and series-x. Returns { Ok, Reason, Count }. -Path lets a test point it at a copy.
function Test-BenchSwitches {
    param([string]$Path = (Join-Path $PSScriptRoot 'fair\switches.json'))
    $r = [ordered]@{ Ok = $false; Reason = ''; Count = 0 }
    if (-not (Test-Path -LiteralPath $Path)) { $r.Reason = "switches file not found: $Path"; return [pscustomobject]$r }
    try { $j = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json }
    catch { $r.Reason = "not valid JSON: $($_.Exception.Message)"; return [pscustomobject]$r }
    $sw = @($j.switches)
    if (-not $sw.Count) { $r.Reason = 'switches array is empty or missing'; return [pscustomobject]$r }
    $r.Count = $sw.Count
    foreach ($e in $sw) {
        $names = @($e.PSObject.Properties.Name)
        if (($names -notcontains 'name') -or ($names -notcontains 'value')) { $r.Reason = "entry without name/value: $($e | ConvertTo-Json -Compress)"; return [pscustomobject]$r }
        if (($e.name -isnot [string]) -or -not $e.name) { $r.Reason = 'entry with a non-string or empty name'; return [pscustomobject]$r }
        if ($e.value -isnot [string]) { $r.Reason = "entry '$($e.name)' has a non-string value"; return [pscustomobject]$r }
    }
    $map = @{}; foreach ($e in $sw) { $map[[string]$e.name] = [string]$e.value }
    if ($map['FRAME_RATE'] -ne '60') { $r.Reason = "FRAME_RATE is '$($map['FRAME_RATE'])', expected '60'"; return [pscustomobject]$r }
    if ($map['UPSCALER'] -ne 'off') { $r.Reason = "UPSCALER is '$($map['UPSCALER'])', expected 'off'"; return [pscustomobject]$r }
    $resNames = @()
    if ($j.resolution) { $resNames = @($j.resolution.PSObject.Properties.Name) }
    if (($resNames -notcontains 'series-s') -or ($resNames -notcontains 'series-x')) { $r.Reason = 'resolution is missing series-s or series-x'; return [pscustomobject]$r }
    if ($sw.Count -ne 48) { $r.Reason = "expected 48 switches, found $($sw.Count)"; return [pscustomobject]$r }
    $r.Ok = $true; $r.Reason = "$($sw.Count) switches, FRAME_RATE=60, UPSCALER=off, resolutions present"
    [pscustomobject]$r
}

# Which privileges this process has. Frame times via ETW need Admin or "Performance Log Users" (S-1-5-32-559); PLU alone passes.
function Get-BenchPrivilege {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $admin = ([Security.Principal.WindowsPrincipal]$id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    $plu = [bool]($id.Groups | Where-Object { $_.Value -eq 'S-1-5-32-559' })
    [pscustomobject]@{ Admin = $admin; PerformanceLogUsers = $plu; Ok = ($admin -or $plu) }
}

function Clear-OrphanBenchEtwSessions {
    # PresentMon runs under a named kernel ETW session (Bench_<Tag>, bench.ps1). If PresentMon is
    # killed or a probe pass crashes, that session stays in logman query -ets undrained and starves
    # later passes of DxgKrnl events (empty frames.csv). Stop every leaked Bench_* session.
    # Returns how many were stopped. Never throws: cleanup must not fail a bench.
    $stopped = 0
    if (-not (Get-Command logman -ErrorAction SilentlyContinue)) { return $stopped }
    $lines = @()
    try {
        $logQuery = Invoke-HiddenProcess -FilePath 'logman' -Arguments @('query', '-ets') -TimeoutMs 3000
        $lines = if ($logQuery -and $logQuery.StdOut) { @($logQuery.StdOut -split "`r?`n") } else { @() }
    } catch { return $stopped }
    foreach ($line in $lines) {
        if ($line -match '^\s*(Bench_[A-Za-z0-9_\-\.]+)\s') {
            $name = $Matches[1]
            try {
                $logStop = Invoke-HiddenProcess -FilePath 'logman' -Arguments @('stop', $name, '-ets') -TimeoutMs 3000
                $logRc = if ($logStop) { $logStop.ExitCode } else { -1 }
                Write-Host "  cleared orphan ETW session $name (logman stop exit $logRc; already-closed is fine)"
                $stopped++
            } catch { }
        }
    }
    return $stopped
}

# Dot-sourced (InvocationName '.') only defines the helpers above and does not start a bench; run it to bench.
if ($MyInvocation.InvocationName -ne '.') {

$isAdmin = (Get-BenchPrivilege).Admin
if ($isAdmin) { $env:PSModulePath = Join-Path $PSHOME 'Modules' }
. "$dir\config.ps1"
. "$dir\scripts\lower_rights.ps1"
# Until this process ends: a build that runs meanwhile must not change what is started here with administrator rights.
if ($isAdmin) { Use-WindowsModules; $global:BenchHeldKit = & $HoldKit $dir }
if ($env:BENCH_GAME_EXE) { $GameExe = $env:BENCH_GAME_EXE }
if ($env:BENCH_BUILD_DIR) { $BuildsDir = $env:BENCH_BUILD_DIR }
"$(Get-Date -Format HH:mm:ss) bench starts"
$Code = $Code.Trim().ToUpper()
if ($Code -in 'AV-XXXX-XXXX', 'AV-7K3Q-9M2P') { "That is the example code, not yours: use the code the actiVIty team gave you."; return }
if ($Code -and $Code -notmatch '^AV-[A-Z0-9]{4}-[A-Z0-9]{4}$') { "The code should look like AV-7K3Q-9M2P: check it and start again."; return }
if (-not $Code) { 'NOTE: no run code (-Code AV-XXXX-XXXX): these results will not be accepted for the site.' }
$env:BENCH_RUN_CODE = $Code
if (-not ($GameExe -and (Test-Path $GameExe))) { "Game not found ('$GameExe'): run '1 - Setup.cmd' first."; exit 1 }

# Gate 1: elevation. Without Admin or PLU PresentMon cannot read ETW and every run would record frame_time_source = none,
# so the bench must not start. Ask Windows to run an elevated wrapper that logs its output and a completion marker for this
# non-elevated parent to follow, then stream that log here while the elevated run continues.
$priv = Get-BenchPrivilege
if (-not $priv.Ok) {
    if ($env:BENCH_ELEVATED_RETRY -eq '1') {
        Write-Host ''
        Write-Host 'STOP: frame times need administrator rights (or membership in "Performance Log Users").' -ForegroundColor Red
        Write-Host 'Without them PresentMon cannot read ETW and every run would record frame_time_source = none.' -ForegroundColor Red
        Write-Host 'Close this window, then right-click "2 - Run bench.cmd" and choose "Run as administrator".' -ForegroundColor Yellow
        exit 1
    }
    $env:BENCH_ELEVATED_RETRY = '1'
    $logDir = Join-Path $env:TEMP 'DoraBench'
    if ([IO.File]::Exists($logDir)) { throw "The elevated log path is a file: $logDir" }
    Assert-SafeTree $logDir -AllowMissing -ParentsOnly
    if (-not [IO.Directory]::Exists($logDir)) { New-Item -ItemType Directory -Force -Path $logDir | Out-Null }
    Assert-SafeTree $logDir
    $stamp = Get-Date -Format 'yyyyMMdd_HHmmss'
    $elevLog = Join-Path $logDir ("elevated-" + $stamp + ".log")
    $donePath = $elevLog + '.done'
    Assert-SafeTree $elevLog -AllowMissing
    Assert-SafeTree $donePath -AllowMissing
    $psExe = (Get-Process -Id $PID).Path
    if (-not $psExe) { $psExe = 'powershell.exe' }
    if ($SwitchesPath -or $PresentMonPath -or $env:BENCH_PRESENTMON) {
        throw 'Custom switches or PresentMon test overrides cannot cross elevation. Use Performance Log Users instead.'
    }
    # Only validated values go into the base64 payload; no value is interpolated into executable code.
    $forward = @{}
    foreach ($name in 'BENCH_BUILD_NAME','BENCH_COMMIT_ID','BENCH_ELEVATED_RETRY','BENCH_RUN_CODE','BENCH_EXTRA_ENV') {
        $value = [Environment]::GetEnvironmentVariable($name)
        if ($null -eq $value) { continue }
        if ($value -match '[\x00-\x1f]') { throw "$name contains an invalid character." }
        if ($name -eq 'BENCH_RUN_CODE' -and $value -and $value -notmatch '^AV-[A-Z0-9]{4}-[A-Z0-9]{4}$') { throw 'BENCH_RUN_CODE is invalid.' }
        $forward[$name] = $value
    }
    $profileValue = [Environment]::GetEnvironmentVariable('BENCH_PROFILE')
    if ($null -ne $profileValue -and $profileValue.Trim() -ne '') {
        if ($profileValue -notin @('series-s','series-x')) { throw 'BENCH_PROFILE must be series-s or series-x.' }
        $forward['BENCH_PROFILE'] = $profileValue
    }
    $slugValue = [Environment]::GetEnvironmentVariable('BENCH_BUILD_SLUG')
    if ($null -ne $slugValue -and $slugValue.Trim() -ne '') {
        if ($slugValue -notmatch '^[A-Za-z0-9._-]+$' -or $slugValue -in '.','..') { throw 'BENCH_BUILD_SLUG is invalid.' }
        $forward['BENCH_BUILD_SLUG'] = $slugValue
    }
    foreach ($item in @(
        @('BENCH_BUILD_EXE','file'), @('BENCH_GAME_EXE','file'), @('BENCH_BUILD_DIR','dir'),
        @('BENCH_RESULTS_DIR','dir'), @('BENCH_DATA_DIR','dir')
    )) {
        $value = [Environment]::GetEnvironmentVariable($item[0])
        if ($null -eq $value -or $value.Trim() -eq '') { continue }
        $forward[$item[0]] = Get-SafeElevatedPath $item[0] $value $item[1]
    }
    foreach ($name in 'BENCH_NVIDIA_HEAP_MB','BENCH_NVIDIA_HEAP_ACTIVE_MB') {
        $value = [Environment]::GetEnvironmentVariable($name)
        if ($null -eq $value -or $value.Trim() -eq '') { continue }
        if ($value -notmatch '^\d{1,5}$') { throw "$name must be a number." }
        $forward[$name] = $value
    }
    $allowNoEtw = [Environment]::GetEnvironmentVariable('BENCH_ALLOW_NO_ETW')
    if ($null -ne $allowNoEtw -and $allowNoEtw.Trim() -ne '') {
        if ($allowNoEtw -notin @('0','1')) { throw 'BENCH_ALLOW_NO_ETW must be 0 or 1.' }
        $forward['BENCH_ALLOW_NO_ETW'] = $allowNoEtw
    }
    $argv = @()
    foreach ($name in 'Code','Only') {
        $value = Get-Variable -Name $name -ValueOnly
        if ($value) { $argv += "-$name"; $argv += [string]$value }
    }
    $kitNow = & $HoldKit $dir
    $payload = @{ kit=$kitNow.Digest; root=$dir; exe=$psExe; script=$PSCommandPath; log=$elevLog; done=$donePath; env=$forward; argv=$argv } | ConvertTo-Json -Compress
    $data = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($payload))
    $wrapper = @"
`$ErrorActionPreference = 'Stop'
`$env:PSModulePath = Join-Path `$PSHOME 'Modules'
`$HoldKit = {$HoldKit}
`$ProgressPreference = 'SilentlyContinue'
`$d = [Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('$data')) | ConvertFrom-Json
foreach (`$name in @([Environment]::GetEnvironmentVariables().Keys | Where-Object { `$_ -like 'BENCH_*' })) { [Environment]::SetEnvironmentVariable(`$name, `$null) }
foreach (`$pair in `$d.env.PSObject.Properties) { [Environment]::SetEnvironmentVariable(`$pair.Name, `$pair.Value) }
foreach (`$targetPath in @(`$d.log, `$d.done)) {
    for (`$part = [IO.Path]::GetFullPath(`$targetPath); `$part; `$part = [IO.Path]::GetDirectoryName(`$part)) {
        `$attrs = `$null
        try { `$attrs = [IO.File]::GetAttributes(`$part) } catch [IO.FileNotFoundException] { } catch [IO.DirectoryNotFoundException] { }
        if (`$null -ne `$attrs -and (`$attrs -band [IO.FileAttributes]::ReparsePoint)) { throw "Refusing reparse point: `$part" }
    }
}
`$argv = @(`$d.argv)
`$rc = 1
try {
    `$held = & `$HoldKit `$d.root
    if (`$held.Digest -ne `$d.kit) { throw 'STOP: the files of the kit changed while Windows asked for administrator rights, so nothing was started.' }
    & `$d.exe -NoProfile -ExecutionPolicy Bypass -File `$d.script @argv *>> `$d.log
    `$rc = `$LASTEXITCODE
    if (`$null -eq `$rc) { `$rc = 0 }
} catch {
    Add-Content -LiteralPath `$d.log -Value ("ERROR: " + `$_.Exception.Message) -Encoding Unicode
    `$rc = 1
}
Set-Content -LiteralPath `$d.done -Value `$rc -Encoding ascii
exit `$rc
"@
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($wrapper))
    Write-Host 'Frame times need administrator rights: asking Windows to relaunch elevated (accept the UAC prompt)...' -ForegroundColor Yellow
    $elevated = $null
    try {
        # Hidden: the elevated run writes everything to $elevLog, which this window and Dora's live console follow.
        # -PassThru: this window has to see when that run is gone.
        $elevated = Start-Process -FilePath $psExe -Verb RunAs -WindowStyle Hidden -WorkingDirectory $dir -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-EncodedCommand', $encoded) -PassThru -ErrorAction Stop
    } catch {
        Write-Host ''
        Write-Host 'STOP: elevation was declined or could not start.' -ForegroundColor Red
        Write-Host 'Frame times via ETW need Admin or Performance Log Users. Re-run from an elevated window.' -ForegroundColor Red
        exit 1
    }
    Write-Host "Elevated run started (hidden window); following log: $elevLog" -ForegroundColor Yellow
    $offset = 0L
    $isUnicode = $false
    $detected = $false
    $stuck = 0
    while ($true) {
        # First whether the elevated run is gone, then its completion marker, which it writes before it ends. A run
        # that is gone without a marker was closed or ended by Windows: nothing more comes from it, and this
        # window would wait for ever.
        $gone = $false
        if ($elevated) { try { $gone = $elevated.HasExited } catch { } }
        $logExists = Test-Path -LiteralPath $elevLog
        $doneExists = Test-Path -LiteralPath $donePath
        $before = $offset
        if ($logExists) {
            $fs = $null
            try {
                $fs = [IO.File]::Open($elevLog, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
                if (-not $detected) {
                    if ($fs.Length -ge 2) {
                        $bom = New-Object byte[] 3
                        $n = $fs.Read($bom, 0, [int][Math]::Min(3, [int64]$fs.Length))
                        if ($n -ge 2 -and $bom[0] -eq 0xFF -and $bom[1] -eq 0xFE) {
                            $isUnicode = $true
                            $offset = 2
                            $detected = $true
                        } elseif ($n -ge 2 -and $bom[0] -eq 0xEF -and $bom[1] -eq 0xBB) {
                            if ($n -ge 3) { $offset = 3; $detected = $true }
                        } else {
                            $offset = 0
                            $detected = $true
                        }
                    }
                }
                if ($detected -and $fs.Length -gt $offset) {
                    [void]$fs.Seek($offset, [IO.SeekOrigin]::Begin)
                    $want = [int][Math]::Min([int64]($fs.Length - $offset), 65536)
                    if ($isUnicode -and ($want % 2 -ne 0)) { $want = $want - 1 }
                    if ($want -gt 0) {
                        $buf = New-Object byte[] $want
                        $read = $fs.Read($buf, 0, $want)
                        if ($read -gt 0) {
                            $offset += $read
                            $chunk = if ($isUnicode) { [Text.Encoding]::Unicode.GetString($buf, 0, $read) } else { [Text.Encoding]::UTF8.GetString($buf, 0, $read) }
                            Write-Host -NoNewline $chunk
                        }
                    }
                }
            } catch { } finally {
                if ($fs) { $fs.Dispose() }
            }
        }
        if ($doneExists -or $gone) {
            if (-not $logExists) { break }
            $len = (Get-Item -LiteralPath $elevLog -ErrorAction SilentlyContinue).Length
            if ($null -eq $len -or $len -le $offset) { break }
            # Nothing writes to the log any more: an end that cannot be read in ten tries is not waited for.
            if ($offset -eq $before) { $stuck++ } else { $stuck = 0 }
            if ($stuck -ge 10) { break }
        }
        Start-Sleep -Milliseconds 300
    }
    Write-Host ''
    $elevRc = 1
    if (Test-Path -LiteralPath $donePath) {
        try { $elevRc = [int]((Get-Content -LiteralPath $donePath -Raw -ErrorAction Stop).Trim()) } catch { $elevRc = 1 }
        Remove-Item -LiteralPath $donePath -Force -ErrorAction SilentlyContinue
    } else {
        Write-Host 'STOP: the elevated run is gone and left no result: something closed it, or Windows ended it. Close the game if it is still open, then start the bench again.' -ForegroundColor Red
    }
    exit $elevRc
}

$orphans = Clear-OrphanBenchEtwSessions
"$(Get-Date -Format HH:mm:ss) ETW orphan cleanup: stopped $orphans leaked Bench_* session(s)"

# Gate 2: PresentMon. Must be the bundled Intel PresentMon 2.6.1 (SHA256), not NVIDIA FrameView 1.9.
$pmPath = if ($PresentMonPath) { $PresentMonPath } else { $BenchPresentMon }
if ($PresentMonPath -and -not $env:BENCH_PRESENTMON) { $env:BENCH_PRESENTMON = $PresentMonPath }
try { $pmv = Assert-PresentMon -Path $pmPath }
catch {
    Write-Host ''
    Write-Host "STOP: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
"$(Get-Date -Format HH:mm:ss) PresentMon OK: $pmPath ($($pmv.Reason))"
if ($isAdmin) {
    # The tools that run with administrator rights, as copies that no build can change or put a DLL beside.
    $global:BenchToolsFolder = New-ProtectedFolder
    $global:BenchPresentMonCopy = Join-Path $global:BenchToolsFolder 'PresentMon.exe'
    Copy-Item -LiteralPath $pmPath -Destination $global:BenchPresentMonCopy
    $null = Assert-PresentMon -Path $global:BenchPresentMonCopy
    $global:BenchNvidiaInspector = ''
    $npi = foreach ($tools in (Join-Path $dir 'tools'), (Join-Path $dir '..\..\tools')) {
        if (Test-Path -LiteralPath $tools -PathType Container) { Get-ChildItem -LiteralPath $tools -Recurse -Depth 2 -Filter 'nvidiaProfileInspector.exe' -File -ErrorAction SilentlyContinue }
    }
    $npi = @($npi)[0]
    if ($npi) {
        $npiFolder = Join-Path $global:BenchToolsFolder 'inspector'
        $null = New-Item -ItemType Directory -Path $npiFolder
        Get-ChildItem -LiteralPath $npi.DirectoryName -File | Where-Object { $_.Name -eq $npi.Name -or $_.Name -eq "$($npi.Name).config" -or $_.Extension -eq '.xml' } |
            Copy-Item -Destination $npiFolder
        $global:BenchNvidiaInspector = Join-Path $npiFolder $npi.Name
    }
}

# Gate 3: switches.json. Parse and validate the fair set before pass 1; abort on any drift.
$swPath = if ($SwitchesPath) { $SwitchesPath } else { Join-Path $dir 'fair\switches.json' }
$swCheck = Test-BenchSwitches -Path $swPath
if (-not $swCheck.Ok) {
    Write-Host ''
    Write-Host "STOP: fair switches check failed: $($swCheck.Reason)" -ForegroundColor Red
    Write-Host "Expected fair\switches.json with 48 switches, FRAME_RATE=60, UPSCALER=off, series-s + series-x resolutions." -ForegroundColor Red
    exit 1
}
"$(Get-Date -Format HH:mm:ss) switches.json OK: $($swCheck.Reason)"

# Snapshot switches.json (bytes + SHA256) so any external mutation during the run can be undone before packing.
$swBytes = [IO.File]::ReadAllBytes($swPath)
$swHash = (Get-FileHash -LiteralPath $swPath -Algorithm SHA256).Hash
function Restore-Switches {
    $cur = if (Test-Path -LiteralPath $swPath) { (Get-FileHash -LiteralPath $swPath -Algorithm SHA256).Hash } else { '' }
    if ($cur -ne $swHash) {
        [IO.File]::WriteAllBytes($swPath, $swBytes)
        Write-Host "WARNING: $swPath changed during the run; restored the pre-run snapshot (SHA256 $swHash)." -ForegroundColor Yellow
    }
}

# The results root: Dora sends a user-owned folder (BENCH_RESULTS_DIR) when the kit's own
# results folder is write-denied (os error 5), so the run can start without a UAC prompt.
$resultsDir = if ($env:BENCH_RESULTS_DIR) { $env:BENCH_RESULTS_DIR } else { Join-Path $dir 'results' }
New-Item -ItemType Directory -Force $resultsDir, "$dir\zips", "$dir\gamelogs" | Out-Null
$envBuildSlug = if ($env:BENCH_BUILD_SLUG) { $env:BENCH_BUILD_SLUG.Trim() } else { '' }
# The name gets into folders, into queue.txt and into the launcher below.
if ($envBuildSlug -and $envBuildSlug -cnotmatch '\A[A-Za-z0-9_-](?:\.?[A-Za-z0-9_-])*\z') {
    "STOP: the build's name '$envBuildSlug' cannot be used for files (letters, digits, '.', '_' and '-' only)."
    exit 1
}
# The game's output goes to gamelogs\<slug>\play.log; the first generated launchers did not create that folder.
if ($envBuildSlug) { New-Item -ItemType Directory -Force -Path (Join-Path $dir "gamelogs\$envBuildSlug") | Out-Null }
if ($envBuildSlug) {
    $queuePath = Join-Path $dir 'queue.txt'
    $queueLines = @(Get-Content -LiteralPath $queuePath -ErrorAction SilentlyContinue)
    $hasRow = @($queueLines | Where-Object { $_ -and -not $_.StartsWith('#') -and ((($_ -split '\|')[0]).Trim() -eq $envBuildSlug) }).Count -gt 0
    $playRel = "builds\$envBuildSlug\play.ps1"
    $playFile = Join-Path $dir $playRel
    $playText = @'
# Generated by Start-Bench.ps1 for a Dora build, and rewritten when the generator changes: delete this line to keep edits.
. (Join-Path $PSScriptRoot '..\..\config.ps1')
$exe = if ($env:BENCH_BUILD_EXE) { $env:BENCH_BUILD_EXE } else { throw 'BENCH_BUILD_EXE is not set' }
$slug = if ($env:BENCH_BUILD_SLUG) { $env:BENCH_BUILD_SLUG } else { Split-Path -Leaf (Split-Path -Parent $exe) }
$bi = Get-Content -LiteralPath (Join-Path $BuildsDir "build-info\$slug.json") -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
if ($bi -and ($bi.family -in 'larp', 'victory') -and $bi.runExe -and (Test-Path -LiteralPath (Join-Path $BuildsDir "$slug-run\$($bi.runExe)"))) {
    # A build Setup installed: the kit's generic launcher for its family, exactly as Setup's own play.ps1 runs it
    # (bench settings, the bench's save copy, gamelogs\<slug>).
    $BuildName = $slug
    . (Join-Path $Kit "builds\_auto\$($bi.family)-play.ps1")
    return
}
# Any other build: the larp-family command line, `<exe> run <game> --execute --console <console> -- -skipToIIS`.
# Its settings names (LARP_*, or a renamed fork's own such as CLANCY_*): from build-info, else from its --help text.
# Unknown: stop, because with the wrong <prefix>_DATA_DIR it would run on your own saves instead of the bench's copy.
$pfx = if ($bi -and "$($bi.envPrefix)") { "$($bi.envPrefix)" } elseif ($bi -and @($bi.prefixes | Where-Object { $_ }).Count) { "$(@($bi.prefixes | Where-Object { $_ })[0])" } else { '' }
if (-not $pfx -and ((& $exe --help 2>$null | Out-String) -match '\b([A-Z][A-Z0-9]*)_DATA_DIR\b')) { $pfx = $Matches[1] }
if (-not $pfx) { throw "Can't tell which save-folder variable $exe reads (no build-info, no *_DATA_DIR in its --help): run Setup for this build first." }
$ErrorActionPreference = 'Stop'
$data = if ($env:BENCH_DATA_DIR) { $env:BENCH_DATA_DIR } else { Join-Path $BuildsDir "data\$slug" }
New-Item -ItemType Directory -Force -Path $data | Out-Null
Set-Item "env:$($pfx)_DATA_DIR" $data   # the bench's save copy, never your own saves
$benchConsole = if ($env:BENCH_PROFILE -in 'series-s','series-x') { $env:BENCH_PROFILE } else { 'series-s' }
. (Join-Path $Kit 'scripts\launch_env.ps1')
$gameLogs = Join-Path $Kit "gamelogs\$slug"
New-Item -ItemType Directory -Force -Path $gameLogs | Out-Null
# Start-Process writes the output straight to files: through `&`, Windows PowerShell turns each stderr line into an
# error, and $ErrorActionPreference = 'Stop' would end the script on the first one.
$p = Start-Process -FilePath $exe -ArgumentList 'run', "`"$GameExe`"", '--execute', '--console', $benchConsole, '--', '-skipToIIS' `
    -WorkingDirectory (Split-Path -Parent $exe) -NoNewWindow -PassThru `
    -RedirectStandardOutput (Join-Path $gameLogs 'play.log') -RedirectStandardError (Join-Path $gameLogs 'play.log.err')
$null = $p.Handle
$p.WaitForExit()
"exit $($p.ExitCode)"
'@
    $oldPlay = if (Test-Path -LiteralPath $playFile) { [string](Get-Content -LiteralPath $playFile -Raw) } else { '' }
    # Write it when missing. Rewrite one this script generated (the first line above, or the first unmarked version,
    # which ran `<exe> <game>` without `run`); leave a hand-written play.ps1 alone.
    $generated = $oldPlay.StartsWith('# Generated by Start-Bench.ps1') -or $oldPlay.Contains('& $exe $GameExe --console $benchConsole *>')
    if (-not $oldPlay.Trim() -or ($generated -and $oldPlay.Trim() -ne $playText.Trim())) {
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $playFile) | Out-Null
        Set-Content -LiteralPath $playFile -Value $playText -Encoding utf8
    }
    $biDir = Join-Path $BuildsDir 'build-info'
    New-Item -ItemType Directory -Force -Path $biDir | Out-Null
    $biPath = Join-Path $biDir "$envBuildSlug.json"
    $biNow = Get-Content -LiteralPath $biPath -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
    # The process to wait for has the name of the program the play.ps1 above starts, which can differ from the build's
    # own name (larp-6a9850 is larp.exe). With the wrong name the bench never finds the game and the memory watchdog
    # doesn't watch it.
    $installed = $biNow -and ($biNow.family -in 'larp', 'victory') -and $biNow.runExe -and (Test-Path -LiteralPath (Join-Path $BuildsDir "$envBuildSlug-run\$($biNow.runExe)"))
    $gameProc = [IO.Path]::GetFileNameWithoutExtension($(if ($installed) { "$($biNow.runExe)" } else { "$env:BENCH_BUILD_EXE" }))
    if (-not $gameProc) { $gameProc = $envBuildSlug }
    if (-not $hasRow) {
        Add-Content -LiteralPath $queuePath -Value "$envBuildSlug|$playRel|$gameProc||1|2400|BENCH_DATA_DIR|none"
    } elseif ($gameProc -ne $envBuildSlug -and ([string](Get-Content -LiteralPath $playFile -Raw)).StartsWith('# Generated by Start-Bench.ps1')) {
        # Earlier versions wrote the build's own name as the process: correct those rows and keep their other fields.
        $fixed = @($queueLines | ForEach-Object {
            $f = "$_" -split '\|'
            if ($f.Count -ge 3 -and $f[0].Trim() -eq $envBuildSlug -and $f[1] -eq $playRel -and $f[2].Trim() -eq $envBuildSlug) { $f[2] = $gameProc; $f -join '|' } else { $_ }
        })
        if (($fixed -join "`n") -cne ($queueLines -join "`n")) {
            Set-Content -LiteralPath $queuePath -Value $fixed
            "$(Get-Date -Format HH:mm:ss) queue.txt: $envBuildSlug runs as $gameProc.exe, corrected"
        }
    }
    # An exe added by hand: its --help names its settings (<NAME>_DATA_DIR), so the fair switches reach it.
    if (-not $biNow -or (-not $biNow.ready -and -not @($biNow.prefixes | Where-Object { $_ }).Count)) {
        $help = Invoke-BuildProcess -FilePath $env:BENCH_BUILD_EXE -Arguments @('--help') -TimeoutMs 15000
        $biPfx = if ($help -and "$($help.StdOut)`n$($help.StdErr)" -cmatch '\b([A-Z][A-Z0-9]*)_DATA_DIR\b') { $Matches[1] } else { '' }
        [ordered]@{ name = $envBuildSlug; display = $env:BENCH_BUILD_NAME; slug = $envBuildSlug; exe = (Split-Path -Leaf $env:BENCH_BUILD_EXE); commit = $env:BENCH_COMMIT_ID; family = 'larp'; envPrefix = $biPfx; prefixes = @($biPfx | Where-Object { $_ }) } |
            ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $biPath -Encoding ascii
    }
}
$consoles = if ($env:BENCH_PROFILE -in 'series-s','series-x') { @($env:BENCH_PROFILE) } else { @('series-s', 'series-x') }
& "$dir\scripts\pc_info.ps1" | Out-Null
[ordered]@{ code = $Code; kit = '2026-12-24-activity-kit'; standard = 'fair test: console settings at 60 fps, shortcuts off'; started = (Get-Date).ToString('s'); utcOffsetMin = [int][TimeZoneInfo]::Local.GetUtcOffset((Get-Date)).TotalMinutes } |
    ConvertTo-Json | Set-Content "$resultsDir\run-info.json" -Encoding ascii
$games = 'victory', 'larp', 'MiniXS', 'shadder', 'dilih', 'game_scarlett_master'
# Plus every program in the queue (builds added in Setup run under their own names).
$games = @($games + @(Get-Content "$dir\queue.txt" | Where-Object { $_ -and -not $_.StartsWith('#') } | ForEach-Object { ($_ -split '\|')[2] } | Where-Object { $_ -match '\A[\w .()+-]+\z' }) | Select-Object -Unique)   # a "*" would end every program
function Resolve-Kit([string]$p) { if (-not $p) { return $p }; if ([IO.Path]::IsPathRooted($p)) { $p } else { Join-Path $dir $p } }
try {
    $sessionDone = @()
    while ($true) {
        if (Test-Path "$dir\STOP") { 'STOP file: bench ends'; Write-Output ("FAIRBENCH_CANCELLED=" + $resultsDir); break }
        $done = @(Get-Content "$resultsDir\done.txt" -ErrorAction SilentlyContinue)
        if ($Only) { $done = @($done | Where-Object { -not $_.StartsWith("$Only-") }) + @($sessionDone) }
        $runs = foreach ($l in (Get-Content "$dir\queue.txt" | Where-Object { $_ -and -not $_.StartsWith('#') })) {
            $f = $l -split '\|'
            if ($Only -and $f[0] -ne $Only) { continue }
            if ($f[0] -cnotmatch '\A[A-Za-z0-9_-](?:\.?[A-Za-z0-9_-])*\z') { Write-Host "queue.txt: '$($f[0])' is left out, its name cannot be used for files."; continue }
            foreach ($c in $consoles) {
                $n = "$($f[0])-$(if ($c -eq 'series-s') { 'ss' } else { 'sx' })"
                if ($n -notin $done) { [pscustomobject]@{ Name = $n; Console = $c; F = $f } }
            }
        }
        $next = @($runs) | Select-Object -First 1
        if (-not $next) { 'QUEUE EMPTY'; break }
        $f = $next.F
        Get-Process $games -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        $a = @{ Name = $next.Name; Play = (Resolve-Kit $f[1]); Proc = $f[2]; WorldTimeout = [int]$f[5]; Console = $next.Console }
        if ($f[3]) { $a.Preload = Resolve-Kit $f[3] }
        if ($f[4] -eq '1') { $a.Mandatory = $true }
        if ($f.Count -gt 6 -and $f[6]) { $a.DataEnv = $f[6] }
        $a.Rt = if ($f.Count -gt 7 -and $f[7]) { $f[7] } else { 'none' }
        & "$dir\scripts\run_bench.ps1" @a *>&1 | Tee-Object -FilePath "$resultsDir\$($next.Name).log"
        $runExit = $LASTEXITCODE   # run_bench.ps1 ends with "exit 0"; another number is a run that stopped before
        # switches.json must be pristine before this run is packed (Find-Culprit is in-memory only; this catches leaks).
        Restore-Switches
        # A run that stopped before it measured anything is not done: the next start of the bench runs it again.
        if ($runExit) { "$($next.Name) stopped before it measured anything (exit $runExit), so it is not marked as done."; exit $runExit }
        Add-Content "$resultsDir\done.txt" $next.Name
        $sessionDone += $next.Name
        & "$dir\scripts\pack_run.ps1" -Name $next.Name *>&1 | Tee-Object -FilePath "$resultsDir\$($next.Name).log" -Append | Tee-Object -Variable packOut
        $zipPath = @($packOut | ForEach-Object { "$_" } | Where-Object { $_ -like 'PACK_ZIP=*' } | Select-Object -Last 1) -replace '^PACK_ZIP=', ''
        if (-not $zipPath) { $zipPath = Join-Path $dir "zips\$($next.Name).zip" }
        if (Test-Path -LiteralPath $zipPath) { Write-Output ("FAIRBENCH_ZIP=" + $zipPath) }
    }
} catch {
    # A STOP message is written for the user: show it without PowerShell's error dump around it.
    if ("$($_.Exception.Message)" -notlike 'STOP:*') { throw }
    Write-Host ''
    Write-Host $_.Exception.Message -ForegroundColor Red
    exit 1
} finally {
    Restore-Switches
    Clear-OrphanBenchEtwSessions | Out-Null
    if ($global:BenchToolsFolder) { Remove-Item -LiteralPath $global:BenchToolsFolder -Recurse -Force -ErrorAction SilentlyContinue }
    if (Test-Path "$dir\memguard.alive") { New-Item -ItemType File -Force "$dir\memguard.quit" | Out-Null }   # the memory watchdog ends
}
# The bench came to its end. scripts\run.ps1 reads this number: without it, it would be the exit code of the last
# program that the bench started, and a bench that came to its end could not be told from one that stopped.
$global:LASTEXITCODE = 0
"$(Get-Date -Format HH:mm:ss) bench finished. Send the zips in $dir\zips (README.md, 'Step 4')."

}
