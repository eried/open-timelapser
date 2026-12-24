# Builds the Windows app into app\build\windows\x64\runner\Release.
# Works around Visual Studio installs without its CMake part, which `flutter build`
# insists on: any CMake on the PATH will do.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location "$root\engine"
try { cargo build --release --locked -p otl-ffi; if ($LASTEXITCODE) { throw 'The engine did not build.' } } finally { Pop-Location }

Push-Location "$root\app"
try {
    flutter build windows --release
    if ($LASTEXITCODE) {
        # Flutter has written its settings by now, only the last step is missing.
        $vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -property installationVersion
        $year = @{ 16 = '2019'; 17 = '2022'; 18 = '2026' }[[int]$vs.Split('.')[0]]
        cmake -S windows -B build/windows/x64 -G "Visual Studio $($vs.Split('.')[0]) $year" -A x64 -DFLUTTER_TARGET_PLATFORM=windows-x64
        if ($LASTEXITCODE) { throw 'CMake could not set up the build.' }
        cmake --build build/windows/x64 --config Release --target INSTALL
        if ($LASTEXITCODE) { throw 'The app did not build.' }
    }
} finally { Pop-Location }
"Built $root\app\build\windows\x64\runner\Release\opentimelapser.exe"
