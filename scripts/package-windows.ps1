# Builds Yarumi Photo in release mode and puts into dist\:
#   yarumi-photo-<version>-windows-x64.zip         portable folder with the terminal installer and uninstaller
#   yarumi-photo-<version>-windows-x64-setup.exe   the same folder inside a Rust setup program; -NoSetup skips it
#
# Code signing is optional: give the SHA-1 thumbprint of a certificate in your certificate store (-SignCert or
# YARUMI_SIGN_CERT_THUMBPRINT) and your CA's RFC 3161 timestamp URL (-TimestampUrl or YARUMI_SIGN_TIMESTAMP_URL).
# Without it the files are unsigned and Windows SmartScreen warns about them.
param(
    [switch]$NoZip,
    [switch]$NoSetup,
    [string]$SignCert = $env:YARUMI_SIGN_CERT_THUMBPRINT,
    [string]$TimestampUrl = $env:YARUMI_SIGN_TIMESTAMP_URL
)
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot -Parent
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

# The C runtime goes into the programs: vcruntime140.dll is not on every computer.
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml') -p yarumi-photo -p yarumi-installer --bin yarumi-photo --bin yarumi-photo-install --bin yarumi-photo-uninstall
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

foreach ($exe in 'yarumi-photo', 'yarumi-photo-install', 'yarumi-photo-uninstall') {
    $bytes = [IO.File]::ReadAllBytes((Join-Path $root "target\release\$exe.exe"))
    if ([Text.Encoding]::ASCII.GetString($bytes) -match 'vcruntime140') { throw "$exe.exe needs the Visual C++ runtime" }
}

$name = "yarumi-photo-$version-windows-x64"
$out = Join-Path $root "dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null

Copy-Item (Join-Path $root 'target\release\yarumi-photo.exe') $out
Copy-Item (Join-Path $root 'target\release\yarumi-photo-uninstall.exe') $out
Copy-Item (Join-Path $root 'target\release\yarumi-photo-install.exe') $out
python (Join-Path $root 'scripts/licenses.py')
if ($LASTEXITCODE) { throw 'the licence list failed' }
foreach ($f in 'LICENSE', 'README.md', 'CHANGELOG.md', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_LICENSES.html') { Copy-Item (Join-Path $root $f) $out }
$version | Set-Content -Encoding ascii (Join-Path $out 'version.txt')

if ($SignCert) {
    $SignCert = $SignCert -replace '\s', ''
    $cert = @(Get-ChildItem "Cert:\CurrentUser\My\$SignCert", "Cert:\LocalMachine\My\$SignCert" -ErrorAction SilentlyContinue)[0]
    if (-not $cert) { throw "No certificate with thumbprint $SignCert in the CurrentUser or LocalMachine 'My' store." }
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $signtool) { throw 'signtool.exe not found; install the Windows SDK.' }
    $signArgs = @('sign', '/fd', 'SHA256', '/sha1', $SignCert)
    if ($TimestampUrl) {
        $signArgs += '/tr', $TimestampUrl, '/td', 'SHA256'
    } else {
        Write-Warning 'No timestamp URL: the signature stops validating when the certificate expires.'
    }
    function Sign-Exe([string]$path) {
        & $signtool.FullName @signArgs $path
        if ($LASTEXITCODE -ne 0) { throw "signtool sign failed for $path" }
        & $signtool.FullName verify /pa $path
        if ($LASTEXITCODE -ne 0) { throw 'signtool verify failed: is the certificate trusted on this machine?' }
    }
    foreach ($exe in 'yarumi-photo.exe', 'yarumi-photo-install.exe', 'yarumi-photo-uninstall.exe') { Sign-Exe (Join-Path $out $exe) }
    Write-Host "Signed yarumi-photo.exe, yarumi-photo-install.exe and yarumi-photo-uninstall.exe with $($cert.Subject)"
} else {
    Write-Warning 'Unsigned build: no code-signing certificate given (-SignCert / YARUMI_SIGN_CERT_THUMBPRINT).'
}
@"
Yarumi Photo $version
Run yarumi-photo.exe from here, or install it for your user from a terminal: .\yarumi-photo-install.exe  (--help for options)
To keep settings and catalog inside this folder, make an empty file portable.txt next to yarumi-photo.exe.
Licences: LICENSE, THIRD_PARTY_NOTICES.md and THIRD_PARTY_LICENSES.html.
"@ | Set-Content -Encoding utf8 (Join-Path $out 'READ-ME-FIRST.txt')

# The program must start with nothing but Windows' own libraries.
$savedPath = $env:PATH
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $check = Start-Process (Join-Path $out 'yarumi-photo.exe') -ArgumentList '--version' -PassThru -Wait -NoNewWindow
} finally {
    $env:PATH = $savedPath
}
if ($check.ExitCode -ne 0) { throw "yarumi-photo.exe --version failed (exit code $($check.ExitCode))" }

if (-not $NoZip) {
    $zip = "$out.zip"
    if (Test-Path $zip) { Remove-Item -Force $zip }
    Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip
    Write-Host "Wrote $zip"
}
Write-Host "Wrote $out"

if (-not $NoSetup) {
    # The setup carries the same folder as a .tar.gz.
    $payload = Join-Path $root "target\$name-payload.tar.gz"
    tar -czf $payload -C $out .
    if ($LASTEXITCODE -ne 0) { throw 'tar failed' }
    $env:YARUMI_SETUP_PAYLOAD = $payload
    try {
        cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml') -p yarumi-installer --bin yarumi-photo-setup
        if ($LASTEXITCODE -ne 0) { throw 'cargo build of yarumi-photo-setup failed' }
    } finally {
        Remove-Item Env:YARUMI_SETUP_PAYLOAD
    }
    $setup = Join-Path $root "dist\$name-setup.exe"
    Copy-Item -Force (Join-Path $root 'target\release\yarumi-photo-setup.exe') $setup
    if ($SignCert) { Sign-Exe $setup }
    Write-Host "Wrote $setup"
}
