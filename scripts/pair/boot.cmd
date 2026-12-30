@echo off
if /i "%COMPUTERNAME%"=="SWPAIR10" set "node=10"
if /i "%COMPUTERNAME%"=="SWPAIR11" set "node=11"
if not defined node exit /b 1
set "lab=%LOCALAPPDATA%\SwitchlyLab"
if not exist "%lab%" mkdir "%lab%"
mode COM1: BAUD=115200 PARITY=n DATA=8 STOP=1
for %%d in (D E F G H I J) do if exist %%d:\probe.exe (
    cd /d "%lab%" || goto failed
    copy /y %%d:\probe.exe probe.exe >nul || goto failed
    probe.exe --guest
    exit /b
)
powercfg /change standby-timeout-ac 0
powercfg /change monitor-timeout-ac 0
powershell -NoProfile -Command "$ErrorActionPreference='Stop'; $nic=@(Get-NetAdapter -Physical); if ($nic.Count -ne 1) {throw 'Wrong NIC count'}; New-NetIPAddress -InterfaceIndex $nic[0].ifIndex -IPAddress 192.0.2.%node% -PrefixLength 24; New-NetFirewallRule -DisplayName SwitchlyLab -Program '%lab%\probe.exe' -Direction Inbound -Protocol UDP -RemoteAddress 192.0.2.0/24 -Action Allow" || goto failed
reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v SwitchlyPair /t REG_SZ /d "cmd /c C:\pair.cmd" /f || goto failed
echo SWREADY>COM1
shutdown /s /t 5
exit /b
:failed
echo SWFAILED>COM1
pause
