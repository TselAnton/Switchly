@echo off
rem Only runs inside the lab's WinPE. Never clean or delete an existing partition.
if /i not "%SystemDrive%"=="X:" exit /b 1
reg query HKLM\HARDWARE\DESCRIPTION\System\BIOS /v SystemManufacturer | find /i "SWPAIR-LAB" >nul || exit /b 2
for %%d in (D E F G H I J) do if exist %%d:\sources\install.wim set "image=%%d:\sources\install.wim"
if not defined image exit /b 3
if exist W:\ exit /b 4
(
echo select disk 0
echo create partition primary
echo format fs=ntfs quick label=SWPAIR
echo active
echo assign letter=W
) >X:\swpart.txt
diskpart /s X:\swpart.txt || goto failed
dism /Apply-Image /ImageFile:%image% /Index:1 /ApplyDir:W:\ || goto failed
bcdboot W:\Windows /s W: /f BIOS || goto failed
if not exist W:\Windows\Panther mkdir W:\Windows\Panther
copy "%~dp0autounattend.xml" W:\Windows\Panther\unattend.xml || goto failed
copy "%~dp0pair.cmd" W:\pair.cmd || goto failed
wpeutil reboot
exit /b
:failed
echo Failed deploying Switchly lab
pause
exit /b 5
