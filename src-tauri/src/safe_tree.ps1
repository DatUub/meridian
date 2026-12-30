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
