# Instala o TrocarTela no modo UIAccess (setas por cima das miniaturas da barra de tarefas).
# Precisa ser executado como administrador (o instalar.cmd já pede isso).
#
# O que faz:
#  1. Fecha o TrocarTela que estiver rodando.
#  2. Copia o trocartela.exe para "C:\Program Files\TrocarTela" (exigência do UIAccess).
#  3. Cria AQUI um certificado de assinatura de código, assina o .exe, marca o certificado
#     como confiável e APAGA a chave privada. A chave nunca sai deste PC e não pode ser
#     reutilizada para assinar outra coisa.
#  4. Configura para iniciar com o Windows e abre o app.
$ErrorActionPreference = 'Stop'
$subject = 'CN=TrocarTela (assinatura local)'
$origem  = Split-Path -Parent $MyInvocation.MyCommand.Path
$exeOrig = Join-Path $origem 'trocartela.exe'
$destino = Join-Path $env:ProgramFiles 'TrocarTela'
$exe     = Join-Path $destino 'trocartela.exe'

try {
    if (-not (Test-Path $exeOrig)) { throw "Não achei $exeOrig" }

    Write-Host '1/5 Fechando o TrocarTela em execução...'
    Get-Process -Name 'trocartela*' -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 800

    Write-Host "2/5 Copiando para $destino ..."
    New-Item -ItemType Directory -Force -Path $destino | Out-Null
    Copy-Item $exeOrig $exe -Force

    Write-Host '3/5 Criando o certificado e assinando...'
    # Remove certificados de instalações anteriores.
    foreach ($loja in 'Cert:\LocalMachine\Root','Cert:\LocalMachine\TrustedPublisher','Cert:\CurrentUser\My') {
        Get-ChildItem $loja | Where-Object Subject -eq $subject | Remove-Item -Force -ErrorAction SilentlyContinue
    }
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject `
        -CertStoreLocation 'Cert:\CurrentUser\My' -KeyExportPolicy NonExportable `
        -NotAfter (Get-Date).AddYears(10)
    $cer = Join-Path $env:TEMP 'trocartela.cer'
    Export-Certificate -Cert $cert -FilePath $cer | Out-Null
    Import-Certificate -FilePath $cer -CertStoreLocation 'Cert:\LocalMachine\Root' | Out-Null
    Import-Certificate -FilePath $cer -CertStoreLocation 'Cert:\LocalMachine\TrustedPublisher' | Out-Null
    Remove-Item $cer -Force
    $sig = Set-AuthenticodeSignature -FilePath $exe -Certificate $cert -HashAlgorithm SHA256
    # Apaga a chave privada: ninguém consegue assinar mais nada com esse certificado.
    Remove-Item -Path ("Cert:\CurrentUser\My\" + $cert.Thumbprint) -DeleteKey -Force
    if ($sig.Status -ne 'Valid') { throw "A assinatura não ficou válida: $($sig.StatusMessage)" }

    Write-Host '4/5 Configurando para iniciar com o Windows...'
    $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    Set-ItemProperty -Path $run -Name 'TrocarTela' -Value ('"' + $exe + '"')

    Write-Host '5/5 Abrindo o TrocarTela...'
    # Pelo Explorer, para o app rodar como usuário comum (não como administrador).
    Start-Process explorer.exe -ArgumentList ('"' + $exe + '"')

    Write-Host ''
    Write-Host 'Pronto! O TrocarTela está instalado em' $destino -ForegroundColor Green
}
catch {
    Write-Host ''
    Write-Host "Erro: $_" -ForegroundColor Red
}
Read-Host 'Pressione Enter para fechar'
