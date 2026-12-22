# Puts the AI in-betweener (rife-ncnn-vulkan, MIT) and its rife-v4.6 model in third_party/rife,
# from the official release. The Windows build copies that folder next to the app.
param([string]$Zip)
$ErrorActionPreference = 'Stop'
$url = 'https://github.com/nihui/rife-ncnn-vulkan/releases/download/20221029/rife-ncnn-vulkan-20221029-windows.zip'
$out = Join-Path $PSScriptRoot '..\third_party\rife'
if (-not $Zip) {
    $Zip = Join-Path ([IO.Path]::GetTempPath()) 'rife-ncnn-vulkan-20221029-windows.zip'
    if (-not (Test-Path $Zip)) { Invoke-WebRequest $url -OutFile $Zip }
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
New-Item -ItemType Directory -Force (Join-Path $out 'rife-v4.6') | Out-Null
$keep = 'rife-ncnn-vulkan.exe', 'vcomp140.dll', 'LICENSE', 'rife-v4.6/flownet.bin', 'rife-v4.6/flownet.param'
$z = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $Zip))
try {
    foreach ($e in $z.Entries) {
        $rel = $e.FullName -replace '^[^/]+/', ''
        if ($keep -contains $rel) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($e, (Join-Path $out $rel), $true)
        }
    }
} finally { $z.Dispose() }
# The phone's build of it, in a folder of its own, is not counted.
$n = @($keep | Where-Object { Test-Path (Join-Path $out $_) }).Count
if ($n -ne $keep.Count) { throw "Expected $($keep.Count) files in $out, found $n." }
Write-Output "AI in-betweener ready in $((Resolve-Path $out).Path)"
