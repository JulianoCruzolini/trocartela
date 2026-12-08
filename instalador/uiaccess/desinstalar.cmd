@echo off
rem Abre o PowerShell como administrador (o Windows vai pedir confirmacao).
powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process powershell -Verb RunAs -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File \"%~dp0desinstalar.ps1\"'"
