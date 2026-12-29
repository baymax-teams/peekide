; 装着旧名字 SlimStudio 的：新版放在它旁边，装好后把它卸载。设置和项目由程序第一次启动时带过来。
Var OldDir

!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $OldDir HKCU "${WINDOWSUNINSTKEY}\SlimStudio" "InstallLocation"
  ${If} $OldDir != ""
    ; 去掉两边的引号。
    StrCpy $OldDir $OldDir -1 1
    ; 自动更新时没有选目录的页面。
    ReadRegStr $R0 SHCTX "${UNINSTKEY}" "InstallLocation"
    ${If} $PassiveMode = 1
    ${AndIf} $R0 == ""
      ${GetParent} $OldDir $INSTDIR
      StrCpy $INSTDIR "$INSTDIR\${PRODUCTNAME}"
      SetOutPath $INSTDIR
    ${EndIf}
    !insertmacro CheckIfAppIsRunning "$OldDir\slimstudio.exe" "SlimStudio"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $OldDir != ""
    ; 更新时安装程序不建快捷方式，这里照着旧版的补上。
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${If} ${FileExists} "$DESKTOP\SlimStudio.lnk"
      CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
    ; `_?=` 让它就地运行，这样才等得到结束；代价是它删不掉自己。
    ExecWait '"$OldDir\uninstall.exe" /S _?=$OldDir'
    ; 刚结束的程序过一会儿才放开自己的文件。
    ${ForEach} $R0 1 40 + 1
      Delete "$OldDir\uninstall.exe"
      RMDir "$OldDir"
      ${IfNot} ${FileExists} "$OldDir\*.*"
        ${ExitFor}
      ${EndIf}
      Sleep 250
    ${Next}
  ${EndIf}
!macroend

; 卸载前让程序自己清掉“打开方式”、文件夹右键与 peekide:// 的登记，见 src/shell_menu.rs。
!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --unregister-shell'
!macroend
