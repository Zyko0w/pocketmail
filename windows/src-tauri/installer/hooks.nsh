; Déclare Pocket Mail comme client mail possible (liens « mailto: »). Windows laisse toujours
; le choix à l'utilisateur : Paramètres > Applications par défaut.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "Software\Classes\PocketMail.mailto" "" "URL:Message Pocket Mail"
  WriteRegStr HKCU "Software\Classes\PocketMail.mailto" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\PocketMail.mailto\DefaultIcon" "" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\PocketMail.mailto\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  WriteRegStr HKCU "Software\Clients\Mail\Pocket Mail" "" "Pocket Mail"
  WriteRegStr HKCU "Software\Clients\Mail\Pocket Mail\Capabilities" "ApplicationName" "Pocket Mail"
  WriteRegStr HKCU "Software\Clients\Mail\Pocket Mail\Capabilities" "ApplicationDescription" "Client mail léger"
  WriteRegStr HKCU "Software\Clients\Mail\Pocket Mail\Capabilities\URLAssociations" "mailto" "PocketMail.mailto"
  WriteRegStr HKCU "Software\RegisteredApplications" "Pocket Mail" "Software\Clients\Mail\Pocket Mail\Capabilities"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegKey HKCU "Software\Classes\PocketMail.mailto"
  DeleteRegKey HKCU "Software\Clients\Mail\Pocket Mail"
  DeleteRegValue HKCU "Software\RegisteredApplications" "Pocket Mail"
  ; Derniers mails gardés (chiffrés) : rien ne doit rester après la désinstallation.
  RMDir /r "$LOCALAPPDATA\PocketMail\mails"
!macroend
