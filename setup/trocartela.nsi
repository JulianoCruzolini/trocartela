; Instalador do TrocarTela (NSIS). Não precisa de administrador: instala para o usuário atual.
; Gerar: makensis setup/trocartela.nsi  (precisa de ../target/x86_64-pc-windows-gnu/release/trocartela.exe)
Unicode true
SetCompressor /SOLID lzma
!include "MUI2.nsh"

!define APP      "TrocarTela"
!ifndef VERSAO
  !define VERSAO "1.3.5"
!endif
!define EXE      "trocartela.exe"
!define UNINST   "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"
!define RUNKEY   "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APP}"
OutFile "TrocarTela-Instalador.exe"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
RequestExecutionLevel user
ManifestDPIAware true
BrandingText "${APP} ${VERSAO}"

VIProductVersion "${VERSAO}.0"
VIAddVersionKey /LANG=1046 "ProductName" "${APP}"
VIAddVersionKey /LANG=1046 "FileDescription" "Instalador do ${APP}"
VIAddVersionKey /LANG=1046 "FileVersion" "${VERSAO}"
VIAddVersionKey /LANG=1046 "ProductVersion" "${VERSAO}"
VIAddVersionKey /LANG=1046 "LegalCopyright" ""

!define MUI_ICON   "..\assets\app.ico"
!define MUI_UNICON "..\assets\app.ico"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Instalar o ${APP}"
!define MUI_WELCOMEPAGE_TEXT "Mova janelas de uma tela para a outra sem precisar olhar para elas.$\r$\n$\r$\nPare o mouse sobre o ícone de um app na barra de tarefas e gire a rodinha: a janela vai para a outra tela.$\r$\n$\r$\nOs botões laterais do mouse também funcionam: voltar manda para a esquerda, avançar para a direita.$\r$\n$\r$\nO ${APP} fica perto do relógio e inicia junto com o Windows."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Abrir o ${APP} agora"
!define MUI_FINISHPAGE_SHOWREADME "$INSTDIR\LEIA-ME.txt"
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Ver o LEIA-ME"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "PortugueseBR"

; Fecha o TrocarTela que estiver aberto (todas as cópias).
!macro FecharAppFn PREFIX
Function ${PREFIX}FecharApp
  StrCpy $1 0
  laco:
    FindWindow $0 "TrocarTela.Main"
    StrCmp $0 0 fim
    SendMessage $0 0x0010 0 0 /TIMEOUT=2000
    Sleep 200
    IntOp $1 $1 + 1
    IntCmp $1 25 fim laco fim
  fim:
  Sleep 300
FunctionEnd
!macroend
!insertmacro FecharAppFn ""
!insertmacro FecharAppFn "un."

Section "Instalar"
  Call FecharApp
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "..\target\x86_64-pc-windows-gnu\release\${EXE}"
  File "LEIA-ME.txt"
  WriteUninstaller "$INSTDIR\Desinstalar.exe"

  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\${EXE}" 0
  WriteRegStr HKCU "${RUNKEY}" "${APP}" '"$INSTDIR\${EXE}"'

  WriteRegStr   HKCU "${UNINST}" "DisplayName"     "${APP}"
  WriteRegStr   HKCU "${UNINST}" "DisplayVersion"  "${VERSAO}"
  WriteRegStr   HKCU "${UNINST}" "Publisher"       "${APP}"
  WriteRegStr   HKCU "${UNINST}" "DisplayIcon"     "$INSTDIR\${EXE}"
  WriteRegStr   HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr   HKCU "${UNINST}" "UninstallString" '"$INSTDIR\Desinstalar.exe"'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" 600

  ; Atualização automática (instalador rodado pelo próprio app com /S): reabre o app.
  IfSilent 0 +2
    Exec '"$INSTDIR\${EXE}"'
SectionEnd

Section "Uninstall"
  Call un.FecharApp
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\LEIA-ME.txt"
  Delete "$INSTDIR\${APP}.log"
  Delete "$INSTDIR\trocartela.log"
  Delete "$INSTDIR\debug.txt"
  Delete "$INSTDIR\Desinstalar.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  DeleteRegValue HKCU "${RUNKEY}" "${APP}"
  DeleteRegKey HKCU "${UNINST}"
SectionEnd
