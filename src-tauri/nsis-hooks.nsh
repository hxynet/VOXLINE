; Stop every running VOXLINE process before the installer tries to overwrite
; files. The elevated tap helper is a child of voxline.exe and normally
; survives a forced exit of its parent, which used to leave
; voxline-tap-helper.exe locked during upgrades.
!macro VOXLINE_STOP_RUNNING_PROCESSES
  DetailPrint "Stopping running VOXLINE processes..."
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM voxline-tap-helper.exe /T'
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM voxline-overlay.exe /T'
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM voxline-asr.exe /T'
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM voxline.exe /T'
  Sleep 1200
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro VOXLINE_STOP_RUNNING_PROCESSES
!macroend

; The updater may replace files while an old orphaned helper is still around;
; apply the same cleanup before normal uninstall as well.
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro VOXLINE_STOP_RUNNING_PROCESSES
!macroend
