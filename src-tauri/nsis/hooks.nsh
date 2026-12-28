; 卸载前让程序自己清掉“打开方式”、文件夹右键与 slimstudio:// 的登记，见 src/shell_menu.rs。
!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --unregister-shell'
!macroend
