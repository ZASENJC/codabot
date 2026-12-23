Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
XPStyle on
ManifestDPIAware true
SetFont "Microsoft YaHei UI" 9

!ifndef appName
  !define appName "Coda Bot"
!endif
!ifndef appDirName
  !define appDirName "CodaBot"
!endif
!define uninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\${appIdentifier}.stable"
Var removeUserData
Var removeUserDataCheckbox
Var installStep

Name "${appName}"
Caption "${appName}"
BrandingText " "
OutFile "${outputFile}"
InstallDir "$LOCALAPPDATA\Programs\${appDirName}"
; ACT: SDK 会把 InstallLocation 改成 app 子目录，NSIS 独立保存用户选择的安装根目录。
InstallDirRegKey HKCU "${uninstallKey}" "codaInstallDirectory"

ShowInstDetails show

!include MUI2.nsh
!define MUI_ICON "${appIcon}"
!define MUI_UNICON "${appIcon}"
!define MUI_DIRECTORYPAGE_TEXT_TOP "请选择 ${appName} 的安装目录。"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\app\Resources\app\startupLauncher.exe"
!define MUI_FINISHPAGE_RUN_TEXT "立即打开 ${appName}"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW showFinishPage
!insertmacro MUI_PAGE_FINISH
UninstPage custom un.showUninstallOptions un.leaveUninstallOptions
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

!include webview2.nsh
!include nsDialogs.nsh

!macro ensureAppStopped operation
  InitPluginsDir
  ClearErrors
  File "/oname=$PLUGINSDIR\checkRunning.exe" "${runningChecker}"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONSTOP "无法准备运行状态检查程序，已停止${operation}。请重新运行安装或卸载程序。" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
checkRunning:
  nsExec::ExecToStack /TIMEOUT=15000 '"$PLUGINSDIR\checkRunning.exe" "$INSTDIR"'
  Pop $0
  Pop $1
  ${If} $0 != 0
    ${If} $0 == 1
      StrCpy $2 "${appName} 仍在运行，请先关闭此安装目录的应用，再点击“重试”。$\r$\n$INSTDIR$\r$\n$1"
    ${ElseIf} $0 == 3
      StrCpy $2 "检测到外部 MCP 客户端仍连接着 ${appName} 的 stdio 桥接进程。请先关闭对应的外部客户端（或结束下列进程），再点击“重试”。$\r$\n$INSTDIR$\r$\n$1"
    ${Else}
      StrCpy $2 "无法确认 ${appName} 是否已关闭，已停止${operation}。请关闭应用后重试。$\r$\n检测返回码：$0$\r$\n$1"
    ${EndIf}
    DetailPrint "$2"
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$2" /SD IDCANCEL IDRETRY checkRunning
    SetErrorLevel 2
    Abort
  ${EndIf}
!macroend

!macro moveFinishControl control x y width height
  System::Call '*(i ${x},i ${y},i ${width},i ${height})p.r0'
  System::Call 'user32::MapDialogRect(p$mui.FinishPage,p r0)'
  System::Call '*$0(i.r1,i.r2,i.r3,i.r4)'
  System::Free $0
  System::Call 'user32::MoveWindow(p${control},i r1,i r2,i r3,i r4,i 0)'
!macroend

Function showFinishPage
  ShowWindow $mui.FinishPage.Image ${SW_HIDE}
  System::Store "S"
  ; ACT: 保留 MUI 控件与完成行为，使用对话框单位适配字体和 DPI。
  !insertmacro moveFinishControl $mui.FinishPage.Title 12 10 300 28
  !insertmacro moveFinishControl $mui.FinishPage.Text 12 45 300 40
  !insertmacro moveFinishControl $mui.FinishPage.Run 12 90 300 12
  System::Store "L"
FunctionEnd

Function un.onInit
  StrCpy $removeUserData ${BST_UNCHECKED}
FunctionEnd

Function un.showUninstallOptions
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    SetErrorLevel 2
    Quit
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 24u "即将卸载 ${appName}，点击“卸载”继续。"
  Pop $0
  ${NSD_CreateCheckbox} 0 36u 100% 14u "同时删除用户数据"
  Pop $removeUserDataCheckbox
  ${NSD_SetState} $removeUserDataCheckbox $removeUserData
  ${NSD_CreateLabel} 12u 56u 94% 36u "删除本安装目录内的设置、素材、插件、项目列表及 WebView2 本地状态（若存在）。勾选后无法恢复；不勾选则保留。"
  Pop $0
  GetDlgItem $0 $HWNDPARENT 1
  ${NSD_SetText} $0 "卸载"
  nsDialogs::Show
FunctionEnd

Function un.leaveUninstallOptions
  ${NSD_GetState} $removeUserDataCheckbox $removeUserData
FunctionEnd

Section "Install"
  SetShellVarContext current
  StrCpy $installStep "创建安装目录"
  ClearErrors
  CreateDirectory "$INSTDIR"
  IfErrors installFailed
  ; ACT: NSIS 的 GetFullPathName 要求目录已存在；先创建，再通过临时变量保留失败时的原路径。
  StrCpy $installStep "确认安装目录"
  GetFullPathName $0 "$INSTDIR"
  IfErrors installFailed
  StrCpy $INSTDIR $0
  IfFileExists "$INSTDIR\app\*.*" 0 installApp
  ReadINIStr $0 "$INSTDIR\coda.ini" "application" "identifier"
  ${If} $0 != "${appIdentifier}"
    MessageBox MB_OK|MB_ICONSTOP "所选目录中已有不属于 ${appName} 的 app 文件夹，请选择其他安装目录。" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}

installApp:
  ; NSIS 是 x86，Sysnative 指向系统 x64 tar，避免重定向到 SysWOW64。
  IfFileExists "$WINDIR\Sysnative\tar.exe" tarReady 0
    MessageBox MB_OK|MB_ICONSTOP "未找到 Windows 系统 tar.exe，无法解压应用，请更新 Windows 后重试。" /SD IDOK
    SetErrorLevel 2
    Abort
tarReady:
  Call ensureWebView2
  !insertmacro ensureAppStopped "安装"
  ClearErrors
  StrCpy $installStep "创建应用目录"
  SetOutPath "$INSTDIR\app"
  IfErrors installFailed
  StrCpy $installStep "写入安装标识"
  WriteINIStr "$INSTDIR\coda.ini" "application" "identifier" "${appIdentifier}"
  IfErrors installFailed
  StrCpy $installStep "保存安装目录"
  WriteINIStr "$INSTDIR\coda.ini" "application" "installDirectory" "$INSTDIR"
  IfErrors installFailed
  StrCpy $installStep "创建更新文件目录"
  SetOutPath "$INSTDIR\self-extraction"
  IfErrors installFailed
  StrCpy $installStep "释放应用压缩包"
  File "/oname=${appHash}.tar" "${appTar}"
  IfErrors installFailed
  ; 重新解压前清理包内插件副本，避免旧构建的文件残留并在下次启动时被同步。
  StrCpy $installStep "更新内置插件文件"
  IfFileExists "$INSTDIR\app\Resources\app\nodes\*.*" 0 +2
    RMDir /r "$INSTDIR\app\Resources\app\nodes"
  IfFileExists "$INSTDIR\app\Resources\app\tools\*.*" 0 +2
    RMDir /r "$INSTDIR\app\Resources\app\tools"
  IfFileExists "$INSTDIR\app\Resources\app\skills\*.*" 0 +2
    RMDir /r "$INSTDIR\app\Resources\app\skills"
  IfFileExists "$INSTDIR\app\Resources\app\overlay\*.*" 0 +2
    RMDir /r "$INSTDIR\app\Resources\app\overlay"
  IfErrors installFailed
  ; ACT: 仅打包一份 tar，释放应用后保留原文件作为增量更新基线。
  nsExec::ExecToStack '"$WINDIR\Sysnative\tar.exe" -xf "$INSTDIR\self-extraction\${appHash}.tar" -C "$INSTDIR\app" --strip-components=1'
  Pop $0
  Pop $1
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONSTOP "应用解压失败，请确认目标目录可写并关闭正在运行的 ${appName} 后重试。$\r$\n解压返回码：$0$\r$\n$1" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  StrCpy $installStep "检查应用启动文件"
  IfFileExists "$INSTDIR\app\bin\launcher.exe" 0 installFailed
  IfFileExists "$INSTDIR\app\Resources\app\startupLauncher.exe" 0 installFailed
  StrCpy $installStep "设置应用启动目录"
  SetOutPath "$INSTDIR\app\bin"
  IfErrors installFailed
  StrCpy $installStep "生成卸载程序"
  WriteUninstaller "$INSTDIR\UninstallNSIS.exe"
  IfErrors installFailed
  StrCpy $installStep "写入系统卸载信息"
  WriteRegStr HKCU "${uninstallKey}" "DisplayName" "${appName}"
  WriteRegStr HKCU "${uninstallKey}" "DisplayVersion" "${appVersion}"
  WriteRegStr HKCU "${uninstallKey}" "DisplayIcon" "$INSTDIR\app\Resources\app.ico"
  WriteRegStr HKCU "${uninstallKey}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${uninstallKey}" "codaInstallDirectory" "$INSTDIR"
  WriteRegStr HKCU "${uninstallKey}" "UninstallString" '$\"$INSTDIR\UninstallNSIS.exe$\"'
  WriteRegStr HKCU "${uninstallKey}" "QuietUninstallString" '$\"$INSTDIR\UninstallNSIS.exe$\" /S'
  IfErrors installFailed
  StrCpy $installStep "注册 coda:// 协议"
  WriteRegStr HKCU "Software\Classes\coda" "" "URL:Coda Bot Protocol"
  WriteRegStr HKCU "Software\Classes\coda" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\coda\DefaultIcon" "" '$\"$INSTDIR\app\Resources\app.ico$\",0'
  WriteRegStr HKCU "Software\Classes\coda\shell\open\command" "" '$\"$INSTDIR\app\Resources\app\protocolLauncher.exe$\" $\"%1$\"'
  IfErrors installFailed
  StrCpy $0 ""
  ClearErrors
  CreateShortCut "$DESKTOP\${appName}.lnk" "$INSTDIR\app\Resources\app\startupLauncher.exe" "" "$INSTDIR\app\Resources\app.ico" 0
  ${If} ${Errors}
    StrCpy $0 "桌面"
  ${EndIf}
  ClearErrors
  CreateDirectory "$SMPROGRAMS"
  CreateShortCut "$SMPROGRAMS\${appName}.lnk" "$INSTDIR\app\Resources\app\startupLauncher.exe" "" "$INSTDIR\app\Resources\app.ico" 0
  ${If} ${Errors}
    ${If} $0 == ""
      StrCpy $0 "开始菜单"
    ${Else}
      StrCpy $0 "桌面和开始菜单"
    ${EndIf}
  ${EndIf}
  ${If} $0 != ""
    ; ACT: 快捷方式不影响程序使用，失败时保留成功安装结果并告知手动启动路径。
    MessageBox MB_OK|MB_ICONEXCLAMATION "${appName} 已安装，但无法创建$0快捷方式。可以从以下位置启动：$\r$\n$INSTDIR\app\Resources\app\startupLauncher.exe" /SD IDOK
  ${EndIf}
  ClearErrors
  Goto installDone

installFailed:
  MessageBox MB_OK|MB_ICONSTOP "安装未完成。$\r$\n失败步骤：$installStep$\r$\n安装目录：$INSTDIR$\r$\n$\r$\n请确认目录可写并关闭 ${appName} 后重试，详细信息见安装窗口。" /SD IDOK
  SetErrorLevel 2
  Abort
installDone:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  GetFullPathName $0 "$INSTDIR"
  ReadINIStr $1 "$INSTDIR\coda.ini" "application" "installDirectory"
  ${If} $0 != $1
    MessageBox MB_OK|MB_ICONSTOP "卸载目录与 ${appName} 的安装目录不一致，已停止卸载。" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  ReadINIStr $0 "$INSTDIR\coda.ini" "application" "identifier"
  ${If} $0 != "${appIdentifier}"
    MessageBox MB_OK|MB_ICONSTOP "无法确认此目录属于 ${appName}，已停止卸载。" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  !insertmacro ensureAppStopped "卸载"
  SetOutPath "$TEMP"
  ; 显示驱动对整台电脑生效，需要管理员权限移除，由用户决定。只有 Coda Bot 附带驱动。
!if "${appIdentifier}" == "local.coda.desktop"
  ClearErrors
  ExecWait '"$INSTDIR\app\bin\launcher.exe" --coda-device-screen-driver status' $0
  ${IfNot} ${Errors}
  ${AndIf} $0 == 0
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "这台电脑上还装有「设备屏幕」的虚拟显示驱动和证书。是否一并移除？$\r$\n$\r$\n移除需要管理员授权。如果其他用户仍在使用，请选择“否”。" /SD IDNO IDNO keepDriver
    ExecShellWait "runas" "$INSTDIR\app\bin\launcher.exe" "--coda-device-screen-driver remove" SW_HIDE
    ClearErrors
    ExecWait '"$INSTDIR\app\bin\launcher.exe" --coda-device-screen-driver status' $0
    ${IfNot} ${Errors}
    ${AndIf} $0 == 0
      MessageBox MB_OK|MB_ICONEXCLAMATION "驱动没有移除，可在设备管理器的“显示适配器”中卸载「Coda Device Screen」。" /SD IDOK
    ${EndIf}
  ${EndIf}
keepDriver:
!endif
  ClearErrors
  RMDir /r "$INSTDIR\app"
  IfErrors uninstallFailed
  RMDir /r "$INSTDIR\self-extraction"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$INSTDIR\.electrobun-uninstall.json"
  Delete "$INSTDIR\.electrobun-update-*.json"
  Delete "$INSTDIR\.electrobun-observed-update-result.json"
  IfErrors uninstallFailed
  ${If} $removeUserData == ${BST_CHECKED}
    RMDir /r "$INSTDIR\data"
    RMDir /r "$INSTDIR\WebView2"
    IfErrors uninstallFailed
  ${EndIf}
  ReadRegStr $0 HKCU "${uninstallKey}" "codaInstallDirectory"
  ${If} $0 == $INSTDIR
    Delete "$DESKTOP\${appName}.lnk"
    Delete "$SMPROGRAMS\${appName}.lnk"
    IfErrors uninstallFailed
  ${EndIf}
  ClearErrors
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${appName}"
  IfErrors skipAutoStartCleanup
  StrCpy $1 '$\"$INSTDIR\app\Resources\app\startupLauncher.exe$\"'
  StrCpy $2 '$\"$INSTDIR\app\bin\launcher.exe$\"'
  ${If} $0 == $1
  ${OrIf} $0 == '$1 --start-hidden'
  ${OrIf} $0 == $2
  ${OrIf} $0 == '$2 --start-hidden'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${appName}"
  ${EndIf}
skipAutoStartCleanup:
  ClearErrors
  ; ACT: 清理成功后才移除卸载入口；文件被占用时保留入口供用户重试。
  Delete "$INSTDIR\UninstallNSIS.exe"
  IfErrors uninstallFailed
  Delete "$INSTDIR\coda.ini"
  IfErrors uninstallMetadataFailed
  ReadRegStr $0 HKCU "${uninstallKey}" "codaInstallDirectory"
  ${If} $0 == $INSTDIR
    DeleteRegKey HKCU "${uninstallKey}"
    IfErrors uninstallMetadataFailed
  ${EndIf}
  ClearErrors
  ReadRegStr $0 HKCU "Software\Classes\coda\shell\open\command" ""
  ${If} $0 == '$\"$INSTDIR\app\Resources\app\protocolLauncher.exe$\" $\"%1$\"'
    DeleteRegKey HKCU "Software\Classes\coda"
    IfErrors uninstallMetadataFailed
  ${EndIf}
  ClearErrors
  RMDir "$INSTDIR"
  ${If} $removeUserData == ${BST_CHECKED}
  ${AndIf} ${Errors}
    MessageBox MB_OK|MB_ICONEXCLAMATION "程序已卸载，但安装目录仍有其他文件，请手动确认：$\r$\n$INSTDIR" /SD IDOK
    SetErrorLevel 2
  ${EndIf}
  Goto uninstallDone
uninstallMetadataFailed:
  MessageBox MB_OK|MB_ICONEXCLAMATION "程序已卸载，但卸载信息清理失败，请检查安装目录及系统的应用列表。$\r$\n$INSTDIR" /SD IDOK
  SetErrorLevel 2
  Goto uninstallDone
uninstallFailed:
  MessageBox MB_OK|MB_ICONSTOP "未能删除全部文件，请关闭 ${appName} 及相关窗口后重新卸载。用户数据仅按刚才的选择处理。" /SD IDOK
  SetErrorLevel 2
  Abort
uninstallDone:
SectionEnd
