; Included by Tauri's NSIS template before the standard pages and before the
; per-language language files. Everything here is prefixed with VOXLINE/Vox to
; avoid colliding with symbols in the generated installer.
!include "nsDialogs.nsh"

Var VoxVadCheckbox
Var VoxInstallVad

; This page is deliberately first. MUI_LANGDLL_DISPLAY runs in .onInit, so the
; user's language choice is already active when the page text is created.
Page custom VoxOptionsPageCreate VoxOptionsPageLeave

Function VoxOptionsPageCreate
  IfSilent VoxOptionsSkip
  ${If} $PassiveMode == 1
    Abort
  ${EndIf}

  !insertmacro MUI_HEADER_TEXT "Installer options" "VOXLINE"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}

  ${If} $LANGUAGE == 1033
    ${NSD_CreateLabel} 0 0 100% 16u "Optional components"
    Pop $1
    ${NSD_CreateLabel} 0 23u 100% 27u "VOXLINE works without a virtual audio cable.$\r$\nVB-CABLE is only needed when your remote control has a voice key and you want to use its microphone in other apps."
    Pop $1
    ${NSD_CreateCheckbox} 0 57u 100% 12u "Also download and run the official VB-CABLE installer"
    Pop $VoxVadCheckbox
  ${Else}
    ${NSD_CreateLabel} 0 0 100% 16u "可选组件"
    Pop $1
    ${NSD_CreateLabel} 0 23u 100% 27u "VOXLINE 不安装虚拟声卡也可以使用。$\r$\n只有遥控器带有语音键，并且需要在其他应用中使用遥控器麦克风时，才需要安装 VB-CABLE。"
    Pop $1
    ${NSD_CreateCheckbox} 0 57u 100% 12u "同时下载并运行 VB-CABLE 官方安装程序"
    Pop $VoxVadCheckbox
  ${EndIf}

  nsDialogs::Show

VoxOptionsSkip:
  Abort
FunctionEnd

Function VoxOptionsPageLeave
  ${NSD_GetState} $VoxVadCheckbox $VoxInstallVad
FunctionEnd

; Stop every running VOXLINE process before the installer tries to overwrite
; files. The elevated tap helper is a child of voxline.exe and normally
; survives a forced exit of its parent, which used to leave
; voxline-tap-helper.exe locked during upgrades. The helper script asks for
; administrator approval when needed because the running app is elevated.
!macro VOXLINE_STOP_RUNNING_PROCESSES
  DetailPrint "Stopping running VOXLINE processes..."
  InitPluginsDir
  File "/oname=$PLUGINSDIR\voxline-stop.ps1" "${TAURIDIR}\nsis-stop-voxline.ps1"
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File "$PLUGINSDIR\voxline-stop.ps1"'
  Pop $R9
  Sleep 600
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro VOXLINE_STOP_RUNNING_PROCESSES
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Remember the installer language for VOXLINE's first window. The app ignores
  ; this file if the user already chose a language in-app, so updates never
  ; override an explicit in-app choice.
  StrCpy $R8 "zh"
  ${If} $LANGUAGE == 1033
    StrCpy $R8 "en"
  ${EndIf}
  ClearErrors
  FileOpen $R7 "$INSTDIR\installer-language.txt" w
  ${IfNot} ${Errors}
    FileWrite $R7 "$R8"
    FileClose $R7
  ${EndIf}

  ${If} $VoxInstallVad == 1
    DetailPrint "Downloading the official VB-CABLE package and opening its installer..."
    InitPluginsDir
    File "/oname=$PLUGINSDIR\voxline-vbcable.ps1" "${TAURIDIR}\nsis-install-vbcable.ps1"
    nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File "$PLUGINSDIR\voxline-vbcable.ps1"'
    Pop $R6
    ${If} $R6 != 0
      MessageBox MB_ICONEXCLAMATION|MB_OK "VB-CABLE was not installed. VOXLINE itself is installed normally. You can retry from the Voice page later.$\r$\n$\r$\nVB-CABLE 未安装成功，但 VOXLINE 已正常安装。稍后可在「语音」页点击「下载安装」重试。"
    ${EndIf}
  ${EndIf}
!macroend

; Apply the same cleanup before normal uninstall as well.
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro VOXLINE_STOP_RUNNING_PROCESSES
!macroend
