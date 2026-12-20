!macro NSIS_HOOK_PREFINISHPAGE
  !define /redef MUI_FINISHPAGE_SHOWREADME_FUNCTION PerfectSyncDesktopShortcut

  Function PerfectSyncDesktopShortcut
    Call CreateOrUpdateDesktopShortcut
    Push "$DESKTOP\${PRODUCTNAME}.lnk"
    Call PerfectSyncShortcutIcon
  FunctionEnd

  Function PerfectSyncShortcutIcon
    Pop $4
    ${IfNot} ${FileExists} "$4"
      Return
    ${EndIf}
    !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
    ${If} $0 P<> 0
      ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
      ${If} $1 P<> 0
        ${IPersistFile::Load} $1 '(r4, ${STGM_READWRITE}).r3'
        ${If} $3 = 0
          ${IShellLink::GetPath} $0 '(.r2, ${NSIS_MAX_STRLEN}, 0, ${SLGP_RAWPATH}).r3'
          ${If} $3 = 0
          ${AndIf} $2 == "$INSTDIR\${MAINBINARYNAME}.exe"
            ${IShellLink::SetIconLocation} $0 '("$INSTDIR\PerfectSync.ico", 0).r3'
            ${If} $3 = 0
              ${IPersistFile::Save} $1 '(r4, 1).r3'
              ${If} $3 = 0
                System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x5, w r4, p 0)'
              ${EndIf}
            ${EndIf}
          ${EndIf}
        ${EndIf}
        ${IUnknown::Release} $1 ""
      ${EndIf}
      ${IUnknown::Release} $0 ""
    ${EndIf}
  FunctionEnd
!macroend

!macro NSIS_HOOK_POSTINSTALL
  Push "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  Call PerfectSyncShortcutIcon
  Push "$DESKTOP\${PRODUCTNAME}.lnk"
  Call PerfectSyncShortcutIcon
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" '"$INSTDIR\PerfectSync.ico",0'
  WriteRegStr SHCTX "Software\Classes\perfectsync\DefaultIcon" "" '"$INSTDIR\PerfectSync.ico",0'
  System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x5, w "$INSTDIR\${MAINBINARYNAME}.exe", p 0)'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Preserve profiles and settings during in-place updates, but make a real
  ; uninstall a clean reset. Perfect Sync keeps its historical Perfect-Sync
  ; storage directory for profile compatibility across in-place updates.
  ${If} $UpdateMode <> 1
    SetShellVarContext current
    RmDir /r "$APPDATA\Perfect-Sync"
    RmDir /r "$APPDATA\${BUNDLEID}"
    RmDir /r "$LOCALAPPDATA\Perfect-Sync"
    RmDir /r "$LOCALAPPDATA\${BUNDLEID}"

    ; Remove the GitHub token stored by keyring 2.x as
    ; <username>.<service> in Windows Credential Manager.
    nsExec::ExecToLog '"$SYSDIR\cmdkey.exe" /delete:github-token.com.artriy.perfectsync'
    Pop $0

    ; The stock uninstaller removes this protocol only when its command matches
    ; exactly. Remove the app-owned key even after a broken or moved install.
    DeleteRegKey HKCU "Software\Classes\perfectsync"

    ; Remove Windows compatibility records that point at this installation.
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store" "$INSTDIR\${MAINBINARYNAME}.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store" "$INSTDIR\Perfect-Sync.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store" "$INSTDIR\Perfect Sync.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store" "$INSTDIR\uninstall.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Persisted" "$INSTDIR\${MAINBINARYNAME}.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Persisted" "$INSTDIR\Perfect-Sync.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Persisted" "$INSTDIR\Perfect Sync.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Persisted" "$INSTDIR\uninstall.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers" "$INSTDIR\${MAINBINARYNAME}.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers" "$INSTDIR\Perfect-Sync.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers" "$INSTDIR\Perfect Sync.exe"
    DeleteRegValue HKCU "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers" "$INSTDIR\uninstall.exe"
  ${EndIf}
!macroend
