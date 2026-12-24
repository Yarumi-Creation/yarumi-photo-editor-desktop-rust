# Updates an installed Yarumi Photo through its own buttons, from a package served on this computer.
#   .\scripts\test-update.ps1 -Dir <folder of a Yarumi Photo install> -Package dist\yarumi-photo-<v>-windows-x64.zip
# It opens the real window and writes the user's Yarumi Photo settings: back settings.json up first.
param([Parameter(Mandatory)][string]$Dir, [Parameter(Mandatory)][string]$Package)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

function Get-Yarumi { Get-Process yarumi-photo -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Join-Path $Dir 'yarumi-photo.exe') } }

function Invoke-Button([string]$name, [int]$seconds) {
    $deadline = (Get-Date).AddSeconds($seconds)
    $what = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $name
    while ((Get-Date) -lt $deadline) {
        $p = Get-Yarumi
        if ($p -and $p.MainWindowHandle -ne 0) {
            $window = [Windows.Automation.AutomationElement]::FromHandle($p.MainWindowHandle)
            $button = $window.FindFirst([Windows.Automation.TreeScope]::Descendants, $what)
            if ($button -and $button.Current.IsEnabled) {
                $press = $null
                # Buttons are invoked; tabs and list entries are switched or selected.
                if ($button.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$press)) { $press.Invoke() }
                elseif ($button.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$press)) { $press.Toggle() }
                else { $button.GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern).Select() }
                Write-Host "pressed '$name'"
                return
            }
        }
        Start-Sleep -Milliseconds 300
    }
    throw "no '$name' button after $seconds s"
}

$marker = Join-Path $Dir 'yarumi-photo-install.txt'
$before = (Get-Item $marker).LastWriteTimeUtc
$server = Start-Process python -ArgumentList "`"$PSScriptRoot\fake-release.py`"", '9.0.0', "`"$Package`"" -PassThru -WindowStyle Hidden
$log = Join-Path ([IO.Path]::GetTempPath()) 'yarumi-photo-update-test.log'
try {
    $env:YARUMI_REPO_URL = 'http://127.0.0.1:8765'
    # The server must be there before the program asks.
    $deadline = (Get-Date).AddSeconds(60)
    while ($true) {
        try { Invoke-WebRequest "$env:YARUMI_REPO_URL/releases/latest" -UseBasicParsing | Out-Null; break }
        catch { if ((Get-Date) -gt $deadline) { throw 'the test server did not start' }; Start-Sleep -Milliseconds 300 }
    }
    $old = Start-Process (Join-Path $Dir 'yarumi-photo.exe') -WorkingDirectory $Dir -PassThru -RedirectStandardOutput $log
    Invoke-Button 'Settings' 60
    Invoke-Button 'About' 20
    Invoke-Button 'Look for a newer version' 20
    Invoke-Button 'Download' 60
    Invoke-Button 'Restart now' 120
    if (-not $old.WaitForExit(30000)) { throw 'Yarumi Photo did not close' }
    $deadline = (Get-Date).AddSeconds(120)
    while (-not (Get-Yarumi) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
    if (-not (Get-Yarumi)) { throw 'Yarumi Photo did not open again' }
    if ((Get-Item $marker).LastWriteTimeUtc -le $before) { throw 'the install was not replaced' }
    Write-Host 'Updated and opened again'
} catch {
    Get-Content $log -ErrorAction SilentlyContinue | Write-Host
    throw
} finally {
    Remove-Item Env:YARUMI_REPO_URL
    Get-Yarumi | Stop-Process -Confirm:$false
    Stop-Process -Id $server.Id -Confirm:$false
}
