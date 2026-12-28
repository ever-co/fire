@echo off
rem SPDX-License-Identifier: Apache-2.0
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -File "%~dp0sign-creator.ps1" "%~1"
exit /b %errorlevel%
