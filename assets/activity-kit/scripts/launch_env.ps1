# Dot-sourced by every bench launcher right before it starts the game (after it has set and cleared its own
# variables, since the larp launchers wipe LARP_*). Gives the launcher what the bench asked for:
#   $benchConsole  'series-s' or 'series-x' from BENCH_CONSOLE (the launcher's own default when unset)
#   BENCH_ENV      'NAME=value;NAME=value': set now, so it wins over the launcher's own values
#                  (the ray tracing switches, rt_profiles.ps1).
# Use: . (Join-Path $PSScriptRoot '..\..\scripts\launch_env.ps1'); then pass $benchConsole where the launcher names the console.
if (-not $benchConsole) { $benchConsole = 'series-s' }
if ($env:BENCH_CONSOLE -in 'series-s', 'series-x') { $benchConsole = $env:BENCH_CONSOLE }
if ($env:BENCH_ENV) {
    $blocked = @('PATH','PATHEXT','COMSPEC','PSMODULEPATH','WINDIR','SYSTEMROOT','TEMP','TMP','APPDATA','LOCALAPPDATA','USERPROFILE','HOMEDRIVE','HOMEPATH','PROGRAMFILES','PROGRAMFILES(X86)','COMMONPROGRAMFILES')
    foreach ($e in ($env:BENCH_ENV -split ';')) {
        $k, $v = $e -split '=', 2
        if (-not $k) { continue }
        $k = $k.Trim()
        if ($k -notmatch '^[A-Za-z_][A-Za-z0-9_]*$') { continue }
        if ($blocked -contains $k.ToUpperInvariant() -or $k -match '^BENCH_') { continue }
        [Environment]::SetEnvironmentVariable($k, $v, 'Process')
    }
}
