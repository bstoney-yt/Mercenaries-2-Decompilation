<#
.SYNOPSIS
  Runs the dev VM's GitHub Actions runner (mercs2-dev) in the signed-in
  user's desktop session, from a scheduled task started at log-on, instead
  of as the Windows service. Needs no admin: the task runs as this user
  (Interactive logon) at normal rights, like the nightly autoplay task.

.DESCRIPTION
  Game checks (docs/game-check.md) start m2-alpha, which wants the GPU of a
  desktop session; a service runs in session 0, which has none to show.
  The task starts C:\actions-runner\run.cmd now and at each log-on, and
  restarts it if it stops. It refuses while the runner service is running
  (two listeners on one registration fight over jobs); stopping the
  service, or setting it to Manual, needs an admin PowerShell:
    Set-Service actions.runner.bstoney-yt-Mercenaries-2-Decompilation.mercs2-dev -StartupType Manual

.EXAMPLE
  .\register-runner-task.ps1               # register and start now
  .\register-runner-task.ps1 -Unregister   # stop the runner and remove the task

.EXAMPLE
  # The second instance (game checks only), already configured in C:\actions-runner-2:
  .\register-runner-task.ps1 -TaskName 'M2 Actions runner 2' -RunnerHome C:\actions-runner-2 `
      -Service actions.runner.bstoney-yt-Mercenaries-2-Decompilation.mercs2-dev-2
#>
[CmdletBinding()]
param(
    [switch]$Unregister,
    [string]$TaskName = 'M2 Actions runner',
    [string]$RunnerHome = 'C:\actions-runner',
    [string]$Service = 'actions.runner.bstoney-yt-Mercenaries-2-Decompilation.mercs2-dev'
)
$ErrorActionPreference = 'Stop'

function Stop-Runner {
    Get-CimInstance Win32_Process | Where-Object {
        $_.ExecutablePath -like "$RunnerHome\bin\Runner.*" -or
        ($_.Name -eq 'cmd.exe' -and $_.CommandLine -like "*$RunnerHome\run.cmd*")
    } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

if ($Unregister) {
    Stop-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction SilentlyContinue
    Stop-Runner
    Write-Output "removed '$TaskName' and stopped the runner"
    return
}

$svc = Get-Service $Service -ErrorAction SilentlyContinue
if ($svc -and $svc.Status -eq 'Running') {
    throw "the runner service $Service is running; stop it first (admin): Stop-Service $Service; Set-Service $Service -StartupType Manual"
}
function Get-Listener {
    Get-Process Runner.Listener -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$RunnerHome\bin\*" }
}
if (Get-Listener) {
    throw "this runner ($RunnerHome Runner.Listener) is already running; nothing changed"
}
New-Item -ItemType Directory -Force (Join-Path $RunnerHome '_diag') | Out-Null

# cmd /s /c strips the outer quotes only, keeping the inner pairs.
$log = Join-Path $RunnerHome '_diag\run-interactive.log'
$action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\cmd.exe" `
    -Argument "/d /s /c `"`"$RunnerHome\run.cmd`" >> `"$log`" 2>&1`"" -WorkingDirectory $RunnerHome
$trigger = New-ScheduledTaskTrigger -AtLogOn -User "$env:USERDOMAIN\$env:USERNAME"
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew `
    -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
$principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Settings $settings `
    -Principal $principal -Force `
    -Description "Mercenaries 2 Rust port: the GitHub Actions runner in $RunnerHome, in the desktop session (tools/game-check)." |
    Out-Null
Start-ScheduledTask -TaskName $TaskName
Start-Sleep -Seconds 15
if (Get-Listener) {
    Write-Output "registered and started '$TaskName'; log: $log"
} else {
    Write-Output "registered '$TaskName', but no Runner.Listener is up yet; see $log"
}
