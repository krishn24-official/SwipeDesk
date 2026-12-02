# Zip the *contents* of a folder with forward-slash paths. Compress-Archive in Windows
# PowerShell writes backslashes ("icons\icon16.png"), which the Chrome Web Store and other
# tools can reject. Works in Windows PowerShell 5.1 and PowerShell 7.
#   ./tools/zip.ps1 -Source chrome-extension -Destination SwipeDesk-Tabs.zip
param(
    [Parameter(Mandatory)] [string] $Source,
    [Parameter(Mandatory)] [string] $Destination
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$root = (Resolve-Path $Source).Path.TrimEnd('\', '/')
# Absolute or relative to the current folder; the file doesn't have to exist yet.
$dest = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
if (Test-Path $dest) { Remove-Item $dest }
$zip = [System.IO.Compression.ZipFile]::Open($dest, 'Create')
try {
    Get-ChildItem $root -Recurse -File | ForEach-Object {
        $entry = $_.FullName.Substring($root.Length + 1).Replace('\', '/')
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $_.FullName, $entry)
    }
} finally {
    $zip.Dispose()
}
