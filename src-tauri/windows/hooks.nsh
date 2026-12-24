!macro NSIS_HOOK_PREINSTALL
  ; Preserve global user settings, configurations, usage ledger, and Agent logins during upgrades.
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Preserve global user settings, configurations, usage ledger, and Agent logins after install/upgrade.
  ; Clean up legacy pre-rename binary if the new helm.exe is in place (/REBOOTOK handles brief exit locks).
  IfFileExists "$INSTDIR\helm.exe" 0 +2
    Delete /REBOOTOK "$INSTDIR\quotadock-desktop.exe"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Never purge global user data prior to uninstall confirmation or during upgrades.
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Remove global user data only on explicit uninstall when the user checked "Delete application data".
  ${If} $DeleteAppDataCheckboxState = 1
    ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RMDir /r "$APPDATA\dev.quotadock.reader"
    RMDir /r "$LOCALAPPDATA\dev.quotadock.reader"
  ${EndIf}
!macroend
