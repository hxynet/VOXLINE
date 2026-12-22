; Stop every running VOXLINE process before the installer tries to overwrite
; files. The elevated tap helper is a child of voxline.exe and normally
; survives a forced exit of its parent, which used to leave
; voxline-tap-helper.exe locked during upgrades.
!macro VOXLINE_STOP_RUNNING_PROCESSES
  DetailPrint "Stopping running VOXLINE processes..."
  InitPluginsDir
  FileOpen $0 "$PLUGINSDIR\voxline-stop.ps1" w
  FileWrite $0 "$$ErrorActionPreference = 'SilentlyContinue'$\r$\n"
  FileWrite $0 "$$names = 'voxline','voxline-overlay','voxline-tap-helper','voxline-asr'$\r$\n"
  FileWrite $0 "$$running = Get-Process -Name $$names -ErrorAction SilentlyContinue$\r$\n"
  FileWrite $0 "if (-not $$running) { exit 0 }$\r$\n"
  FileWrite $0 "$$inner = $\"foreach (`$$n in 'voxline-tap-helper.exe','voxline-overlay.exe','voxline-asr.exe','voxline.exe') { & taskkill.exe /F /IM `$$n /T *> `$$null }; exit 0$\"$\r$\n"
  FileWrite $0 "$$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($$inner))$\r$\n"
  FileWrite $0 "try {$\r$\n"
  FileWrite $0 "  Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand',$$encoded) -ErrorAction Stop$\r$\n"
  FileWrite $0 "  exit 0$\r$\n"
  FileWrite $0 "} catch { exit 1 }$\r$\n"
  FileClose $0
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File "$PLUGINSDIR\voxline-stop.ps1"'
  Sleep 800
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro VOXLINE_STOP_RUNNING_PROCESSES
!macroend

; Apply the same cleanup before normal uninstall as well.
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro VOXLINE_STOP_RUNNING_PROCESSES
!macroend
