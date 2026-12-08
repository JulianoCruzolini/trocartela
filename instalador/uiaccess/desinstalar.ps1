# Remove o TrocarTela instalado pelo instalar.ps1 (inclusive o certificado).
$ErrorActionPreference = 'Continue'
$subject = 'CN=TrocarTela (assinatura local)'
$destino = Join-Path $env:ProgramFiles 'TrocarTela'
Get-Process -Name 'trocartela*' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 800
Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'TrocarTela' -ErrorAction SilentlyContinue
Remove-Item $destino -Recurse -Force -ErrorAction SilentlyContinue
foreach ($loja in 'Cert:\LocalMachine\Root','Cert:\LocalMachine\TrustedPublisher','Cert:\CurrentUser\My') {
    Get-ChildItem $loja | Where-Object Subject -eq $subject | Remove-Item -Force -ErrorAction SilentlyContinue
}
Write-Host 'TrocarTela removido.' -ForegroundColor Green
Read-Host 'Pressione Enter para fechar'
