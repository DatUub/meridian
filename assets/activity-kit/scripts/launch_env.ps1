# Dot-sourced by every bench launcher right before it starts the game (after it has set and cleared its own
# variables, since the larp launchers wipe LARP_*). Gives the launcher what the bench asked for:
#   $benchConsole  'series-s' or 'series-x' from BENCH_CONSOLE (the launcher's own default when unset)
#   BENCH_ENV      'NAME=value;NAME=value': set now, so it wins over the launcher's own values
#                  (the ray tracing switches, rt_profiles.ps1).
# Use: . (Join-Path $PSScriptRoot '..\..\scripts\launch_env.ps1'); then pass $benchConsole where the launcher names the console.
# Whether a queue line or a build record may set this variable: a switch of a build, and never one that decides which
# programs, libraries or scripts get loaded. The same list as in universal\linux_run.py.
function Test-BenchVariable([string]$name) {
    $name -match '\A[A-Za-z][A-Za-z0-9_]*\z' -and
        $name -notmatch '\A(?:LD_|DYLD_|PYTHON|BASH_|COR_|CORECLR_|COMPLUS_|DOTNET_|GIT_|SSH_|CARGO_|RUST|MERIDIAN_)' -and
        $name -notmatch '\A(?:PATH|PATHEXT|COMSPEC|SYSTEMROOT|SYSTEMDRIVE|WINDIR|TEMP|TMP|TMPDIR|HOME|HOMEDRIVE|HOMEPATH|USERPROFILE|APPDATA|LOCALAPPDATA|PROGRAMDATA|ALLUSERSPROFILE|PROGRAMFILES|PROGRAMW6432|COMMONPROGRAMFILES|PSMODULEPATH|SHELL|IFS|ENV|PS4|SHELLOPTS|BASHOPTS|PROMPT_COMMAND|NODE_OPTIONS|NODE_PATH|RUBYOPT|RUBYLIB|PERL5OPT|PERL5LIB|PERL5DB|CLASSPATH|JAVA_TOOL_OPTIONS|_JAVA_OPTIONS|JDK_JAVA_OPTIONS|GCONV_PATH|VK_LAYER_PATH|VK_ADD_LAYER_PATH|__COMPAT_LAYER|XR_RUNTIME_JSON)\z'
}
if (-not $benchConsole) { $benchConsole = 'series-s' }
if ($env:BENCH_CONSOLE -in 'series-s', 'series-x') { $benchConsole = $env:BENCH_CONSOLE }
if ($env:BENCH_ENV) {
    foreach ($e in ($env:BENCH_ENV -split ';')) { $k, $v = $e -split '=', 2; if (-not $k) { continue }; if (-not (Test-BenchVariable $k)) { throw "'$k' is no switch of a build and is not set." }; Set-Item "Env:$k" $v }
}
