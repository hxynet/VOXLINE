; Included by Tauri's NSIS template before the standard pages and language
; files. Prefix every symbol with VOXLINE/Vox to avoid template collisions.
!include "nsDialogs.nsh"

; NSIS remembers the last installer language in the registry and normally
; suppresses the language dialog when that value exists. Always show it so an
; upgrade (and a reinstall on a machine used before) can choose again.
!define MUI_LANGDLL_ALWAYSSHOW

Var VoxVadCheckbox
Var VoxInstallVad

; This page is deliberately first. MUI_LANGDLL_DISPLAY runs in .onInit, so the
; user's language choice is already active when the page text is created.
Page custom VoxOptionsPageCreate VoxOptionsPageLeave

Function VoxOptionsPageCreate
  IfSilent VoxOptionsSkip
  ; The generated template declares its own variables after this include, so
  ; inspect the command line via NSIS registers instead of $PassiveMode.
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/P" $R1
  ${IfNot} ${Errors}
    Abort
  ${EndIf}

  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}

  ${If} $LANGUAGE == 1033
    !insertmacro MUI_HEADER_TEXT "Installer options" "VOXLINE"
    ${NSD_CreateLabel} 0 0 100% 16u "Optional components"
    Pop $1
    ${NSD_CreateLabel} 0 23u 100% 27u "VOXLINE works without a virtual audio cable.$\r$\nVB-CABLE is only needed when your remote control has a voice key and you want to use its microphone in other apps."
    Pop $1
    ${NSD_CreateCheckbox} 0 57u 100% 12u "Also download and run the official VB-CABLE installer"
    Pop $VoxVadCheckbox
  ${Else}
    !insertmacro MUI_HEADER_TEXT "安装选项" "VOXLINE"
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

; Stop every running VOXLINE process before the installer overwrites files.
; The helper is elevated, so taskkill itself needs an elevated child process.
!macro VOXLINE_STOP_RUNNING_PROCESSES
  DetailPrint "Stopping running VOXLINE processes..."
  InitPluginsDir
  FileOpen $R5 "$PLUGINSDIR\voxline-stop.ps1" w
  FileWrite $R5 "$$ErrorActionPreference = 'SilentlyContinue'$\r$\n"
  FileWrite $R5 "$$names = 'voxline','voxline-overlay','voxline-tap-helper','voxline-asr'$\r$\n"
  FileWrite $R5 "$$running = Get-Process -Name $$names -ErrorAction SilentlyContinue$\r$\n"
  FileWrite $R5 "if (-not $$running) { exit 0 }$\r$\n"
  FileWrite $R5 "$$inner = $\"foreach (`$$n in 'voxline-tap-helper.exe','voxline-overlay.exe','voxline-asr.exe','voxline.exe') { & taskkill.exe /F /IM `$$n /T *> `$$null }; exit 0$\"$\r$\n"
  FileWrite $R5 "$$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($$inner))$\r$\n"
  FileWrite $R5 "try {$\r$\n"
  FileWrite $R5 "  Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand',$$encoded) -ErrorAction Stop$\r$\n"
  FileWrite $R5 "  exit 0$\r$\n"
  FileWrite $R5 "} catch { exit 1 }$\r$\n"
  FileClose $R5
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File "$PLUGINSDIR\voxline-stop.ps1"'
  Pop $R9
  Sleep 700
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro VOXLINE_STOP_RUNNING_PROCESSES
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Remember the installer language for VOXLINE's first window. The installer
  ; always asks for a language, so its explicit selection becomes the default
  ; app language after installation or upgrade.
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
    FileOpen $R5 "$PLUGINSDIR\voxline-vbcable.ps1" w
    FileWrite $R5 "$$ErrorActionPreference = 'Stop'$\r$\n"
    FileWrite $R5 "$$dir = Join-Path $$env:TEMP 'VOXLINE-vbcable-install'$\r$\n"
    FileWrite $R5 "New-Item -ItemType Directory -Force -Path $$dir | Out-Null$\r$\n"
    FileWrite $R5 "$$zip = Join-Path $$dir 'VBCABLE_Driver_Pack46.zip'$\r$\n"
    FileWrite $R5 "& curl.exe -L --fail --silent --show-error --max-time 300 -o $$zip 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'$\r$\n"
    FileWrite $R5 "if ($$LASTEXITCODE -ne 0) { exit 20 }$\r$\n"
    FileWrite $R5 "try { Expand-Archive -LiteralPath $$zip -DestinationPath $$dir -Force } catch { exit 21 }$\r$\n"
    FileWrite $R5 "$$setup = Join-Path $$dir 'VBCABLE_Setup_x64.exe'$\r$\n"
    FileWrite $R5 "if (-not (Test-Path -LiteralPath $$setup)) { exit 22 }$\r$\n"
    FileWrite $R5 "try {$\r$\n"
    FileWrite $R5 "  $$process = Start-Process -FilePath $$setup -WorkingDirectory $$dir -Verb RunAs -Wait -PassThru -ErrorAction Stop$\r$\n"
    FileWrite $R5 "  exit $$process.ExitCode$\r$\n"
    FileWrite $R5 "} catch { exit 23 }$\r$\n"
    FileClose $R5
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
