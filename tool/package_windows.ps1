# Packs the built Windows app into out\windows:
#   ...-windows-x64.zip         unzip and run (GitHub)
#   ...-windows-x64-setup.exe   installer (GitHub), when Inno Setup 6 is installed
#   ...-store.msix              for Partner Center, unsigned: Microsoft signs it
# Run tool\build_windows.ps1 first, or pass -Build.
param([switch]$Build)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if ($Build) { & "$PSScriptRoot\build_windows.ps1" }
$version = [regex]::Match((Get-Content "$root\app\pubspec.yaml" -Raw), '(?m)^version: (\d+\.\d+\.\d+)').Groups[1].Value
if (-not $version -or $version.StartsWith('0.')) { throw "The Store takes no version starting with 0: '$version'." }
$release = "$root\app\build\windows\x64\runner\Release"
$out = "$root\out\windows"
$files = "$out\files"
$store = "$out\store"
foreach ($d in $files, $store) { if (Test-Path $d) { Remove-Item $d -Recurse -Force } }
New-Item -ItemType Directory -Force $files, "$store\Assets" | Out-Null

Copy-Item "$release\*" $files -Recurse -Exclude '*.exp', '*.lib', '*.pdb'
Copy-Item "$root\LICENSE", "$root\THIRD_PARTY.md", "$root\app\assets\licences.txt" $files
# The other systems' copies of the in-betweener lie next to the PC's.
foreach ($d in 'android', 'linux', 'macos') { if (Test-Path "$files\rife\$d") { Remove-Item "$files\rife\$d" -Recurse } }
if (-not (Test-Path "$files\rife\rife-ncnn-vulkan.exe")) { throw 'The AI in-betweener is missing: run tool\get_rife.ps1 and build again.' }
# The Visual C++ runtime goes along, so nothing else has to be installed.
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -property installationPath
$crt = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" -Directory | Sort-Object { [version]$_.Parent.Parent.Name } | Select-Object -Last 1
if (-not $crt) { throw 'The Visual C++ runtime files were not found.' }
'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll' | ForEach-Object { Copy-Item (Join-Path $crt $_) $files }

$name = "OpenTimelapser-$version"
$zip = "$out\$name-windows-x64.zip"
Compress-Archive "$files\*" $zip -Force

$sdk = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" | Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1).DirectoryName
$manifest = "$root\packaging\windows\AppxManifest.xml"
python "$PSScriptRoot\store_icons.py" "$root\app\windows\runner\resources\app_icon.ico" "$store\Assets"
if ($LASTEXITCODE) { throw 'The Store icons could not be made.' }
# Lists the icons with their sizes, while nothing else is in the folder.
& "$sdk\makepri.exe" new /o /pr $store /cf "$root\packaging\windows\priconfig.xml" /mn $manifest /of "$store\resources.pri" | Out-Null
if ($LASTEXITCODE) { throw 'The Store icons could not be listed.' }
Copy-Item "$files\*" $store -Recurse
(Get-Content $manifest -Raw).Replace('@VERSION@', "$version.0") | Set-Content "$store\AppxManifest.xml" -NoNewline
& "$sdk\makeappx.exe" pack /o /d $store /p "$out\$name-store.msix" | Select-Object -Last 2
if ($LASTEXITCODE) { throw 'The Store package could not be made.' }

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
    & $iscc /Q "/DVersion=$version" "/DFiles=$files" "/DOut=$out" "$root\packaging\windows\installer.iss"
    if ($LASTEXITCODE) { throw 'The installer could not be made.' }
} else { Write-Warning 'No installer: Inno Setup 6 is not installed.' }
Get-ChildItem $out -File | Select-Object Name, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }
