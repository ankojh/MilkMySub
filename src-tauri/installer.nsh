; By default, an upgrade runs the old uninstaller first. Without /UPDATE that
; uninstaller removes the user's "Start at login" entry. The installer runs it
; in the install folder. A normal uninstall runs from a temporary copy.
Var LoginEntry

!macro NSIS_HOOK_PREUNINSTALL
  ReadRegStr $LoginEntry HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $EXEDIR == $INSTDIR
  ${AndIf} $LoginEntry != ""
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" "$LoginEntry"
  ${EndIf}
!macroend
