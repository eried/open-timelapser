# Makes the key that signs the Android app, once and for all, and gives it to GitHub so releases
# can be signed there. Run it yourself in a terminal: pwsh tool\make_android_key.ps1
#
# Keep a copy of the key file and its password somewhere safe. Android takes an update only if it
# is signed with the same key, so without them nobody could update the app any more.
$ErrorActionPreference = 'Stop'
$file = Join-Path $HOME '.android\open-timelapser.jks'
if (Test-Path $file) { throw "There is a key already: $file. A second one could not update apps signed with the first." }
$keytool = (Get-Command keytool -ErrorAction SilentlyContinue)?.Source
if (-not $keytool) { throw 'keytool is missing. It comes with Java.' }

$a = Read-Host 'A password for the key, 8 letters or more' -AsSecureString
$b = Read-Host 'Once more' -AsSecureString
$plain = [Net.NetworkCredential]::new('', $a).Password
if ($plain -cne [Net.NetworkCredential]::new('', $b).Password) { throw 'The two were not the same.' }
if ($plain.Length -lt 8) { throw 'That is too short.' }

New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
$env:OTL_KEY_PASSWORD = $plain
try {
    # The name is seen by anyone who looks at the app's signature, so it is only the app's.
    & $keytool -genkeypair -keystore $file -alias timelapser -keyalg RSA -keysize 4096 -validity 20000 `
        -storepass:env OTL_KEY_PASSWORD -keypass:env OTL_KEY_PASSWORD -dname 'CN=Open Timelapser'
    if ($LASTEXITCODE) { throw 'The key could not be made.' }
    [Convert]::ToBase64String([IO.File]::ReadAllBytes($file)) | gh secret set ANDROID_KEY
    if ($LASTEXITCODE) { throw "The key is at $file, but GitHub did not take it. Is gh signed in?" }
    $plain | gh secret set ANDROID_KEY_PASSWORD
    if ($LASTEXITCODE) { throw "The key is at $file, but GitHub did not take its password." }
} finally {
    Remove-Item Env:OTL_KEY_PASSWORD
}
"Done. The key is at $file. Copy it, and its password, to a safe place now."
