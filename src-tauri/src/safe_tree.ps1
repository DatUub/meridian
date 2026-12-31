function Assert-SafeTree([string]$Path, [switch]$ParentsOnly) {
    $full = [IO.Path]::GetFullPath($Path)
    for ($part = $full; $part; $part = [IO.Path]::GetDirectoryName($part)) {
        try { $attrs = [IO.File]::GetAttributes($part) }
        catch [IO.FileNotFoundException] { throw "Path not found: $part" }
        catch [IO.DirectoryNotFoundException] { throw "Path not found: $part" }
        if ($attrs -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing reparse point: $part" }
    }
    if ($ParentsOnly -or -not [IO.Directory]::Exists($full)) { return }
    foreach ($child in [IO.Directory]::EnumerateFileSystemEntries($full)) {
        $attrs = [IO.File]::GetAttributes($child)
        if ($attrs -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing reparse point: $child" }
        if ($attrs -band [IO.FileAttributes]::Directory) { Assert-SafeTree $child }
    }
}

function Get-WriteAllowedSids([string]$Path) {
    # FileSystemRights values are stable regardless of the display language. Include
    # data writes, append, attribute/EA writes, delete, ACL/owner changes and generic writes.
    $writeMask = [int64](2 + 4 + 16 + 256 + 65536 + 262144 + 524288 + 268435456 + 1073741824)
    $acl = Get-Acl -LiteralPath $Path
    foreach ($rule in $acl.Access) {
        if ($rule.AccessControlType -ne [Security.AccessControl.AccessControlType]::Allow) { continue }
        try { $sid = $rule.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value }
        catch { continue }
        if (([int64]$rule.FileSystemRights -band $writeMask) -ne 0) { $sid }
    }
}

function Assert-NoUntrustedWrite {
    param(
        [Parameter(Mandatory=$true)][string]$Path,
        [string[]]$ExtraSids = @()
    )
    Assert-SafeTree $Path
    $untrusted = @('S-1-1-0', 'S-1-5-32-545', 'S-1-5-11', 'S-1-5-7', 'S-1-5-32-546', 'S-1-5-4') + @($ExtraSids)
    $found = @(Get-WriteAllowedSids $Path | Where-Object { $untrusted -contains $_ } | Sort-Object -Unique)
    if ($found.Count -gt 0) {
        throw ("Refusing {0}: these accounts can change it: {1}" -f $Path, ($found -join ', '))
    }
}
