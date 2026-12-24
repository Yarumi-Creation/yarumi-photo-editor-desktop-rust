# Installs Yarumi Photo for the current user on Windows x64 (no administrator rights):
#   irm https://raw.githubusercontent.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust/main/install.ps1 | iex
# Options go to the installer: & ([scriptblock]::Create((irm <the same address>))) --dir D:\YarumiPhoto
# $env:YARUMI_VERSION = '0.2.0' picks a version; the default is the latest release.

# Yarumi's "Update now" runs this same script with YARUMI_UPDATE_PID and YARUMI_UPDATE_DIR set.
# In a block, so nothing here changes the settings of the terminal it runs in.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads very slow in Windows PowerShell
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 'Tls12'
    $repo = 'https://github.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust'
    if ($env:YARUMI_REPO_URL) { $repo = $env:YARUMI_REPO_URL }
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'Yarumi Photo needs 64-bit Windows.' }

    $version = $env:YARUMI_VERSION
    if (-not $version) {
        $api = $repo.Replace('https://github.com', 'https://api.github.com/repos')
        $version = (Invoke-RestMethod "$api/releases/latest").tag_name
    }
    $version = $version -replace '^v'
    $zip = "yarumi-photo-$version-windows-x64.zip"

    $tmp = Join-Path ([IO.Path]::GetTempPath()) "yarumi-photo-$([guid]::NewGuid())"
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "Downloading Yarumi Photo $version..."
        foreach ($f in 'SHA256SUMS', $zip) {
            $url = "$repo/releases/download/v$version/$f"
            try { Invoke-WebRequest $url -OutFile (Join-Path $tmp $f) -UseBasicParsing }
            catch { throw "Could not download $url ($($_.Exception.Message))" }
        }
        $line = Get-Content (Join-Path $tmp 'SHA256SUMS') | Where-Object { $_.EndsWith(" $zip") }
        if (-not $line) { throw "No checksum for $zip." }
        if ((Get-FileHash (Join-Path $tmp $zip) -Algorithm SHA256).Hash -ne ($line -split ' ')[0]) {
            throw 'The download is damaged (wrong checksum).'
        }
        # A folder of its own: the installer copies everything beside itself.
        $app = Join-Path $tmp 'app'
        Expand-Archive (Join-Path $tmp $zip) $app
        $cli = Join-Path $app 'yarumi-photo-install.exe'
        if ($env:YARUMI_UPDATE_PID) {
            # Yarumi answers "go" when the user restarts it; if it closes without that, nothing is installed.
            [Console]::Out.WriteLine('ready')
            if ([Console]::In.ReadLine() -ne 'go') { return }
            Wait-Process -Id $env:YARUMI_UPDATE_PID -Timeout 60 -ErrorAction SilentlyContinue
            $ErrorActionPreference = 'Continue' # its progress goes to stderr
            $dir = $env:YARUMI_UPDATE_DIR
            $log = & $cli --update --dir $dir 2>&1 | ForEach-Object { "$_" }
            if ($LASTEXITCODE) {
                $env:YARUMI_UPDATE_FAILED = ($log | Select-Object -Last 1) -replace '^.*yarumi-photo-install: '
            }
            Start-Process (Join-Path $dir 'yarumi-photo.exe') -WorkingDirectory $dir
            return
        }
        & $cli -y @args
        if ($LASTEXITCODE) { throw "The installer failed ($LASTEXITCODE)." }
    } finally {
        Remove-Item $tmp -Recurse -Force
    }
} @args
