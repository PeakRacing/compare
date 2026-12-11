Unicode true
SetCompressor /SOLID lzma
CRCCheck force
RequestExecutionLevel user

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WordFunc.nsh"
!include "x64.nsh"
!include "Win\COM.nsh"

!define PRODUCT "Compare"
!define PRODUCT_ID "dev.codecomparison.native.preview"
!define APP "Compare.exe"
!define LEGACY_APP "ccmp-native-preview.exe"
!define UNINSTALLER "ccmp-native-uninstall.exe"
!define MARKER ".ccmp-native-install.ini"
!define STAGING ".ccmp-native-staging"
!ifdef CCMP_TEST_REGISTRATION
    !ifndef CCMP_TEST_DIR
        !error "Test registration requires a fixed test install directory."
    !endif
    !define CCMP_REGISTER_INSTALLATION
    !define REGKEY "Software\CodeComparisonNativeSetupQA-${CCMP_TEST_REGISTRATION}"
    !define CCMP_PROGRAMS "${CCMP_TEST_PROGRAMS}"
!else
    !ifndef CCMP_TEST_DIR
        !define CCMP_REGISTER_INSTALLATION
        !define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}"
        !define CCMP_PROGRAMS "$SMPROGRAMS"
    !endif
!endif
!ifdef CCMP_REGISTER_INSTALLATION
    !define SHORTCUT "${CCMP_PROGRAMS}\${PRODUCT}.lnk"
!endif
!define FILE_ATTEMPTS 20
!define FILE_RETRY_MS 50

Name "${PRODUCT}"
OutFile "${CCMP_OUT}"
!ifdef CCMP_TEST_DIR
    InstallDir "${CCMP_TEST_DIR}"
    SilentInstall silent
    SilentUnInstall silent
!else
    InstallDir "$LOCALAPPDATA\Programs\${PRODUCT}"
!endif

!define MUI_ICON "${CCMP_ICON}"
!define MUI_UNICON "${CCMP_ICON}"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!ifndef CCMP_TEST_DIR
    !define MUI_FINISHPAGE_RUN "$INSTDIR\${APP}"
    !define MUI_FINISHPAGE_RUN_NOTCHECKED
!endif
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

VIProductVersion "${CCMP_VERSION}.0"
VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductName" "${PRODUCT}"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileDescription" "${PRODUCT} Setup"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileVersion" "${CCMP_VERSION}"
VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductVersion" "${CCMP_VERSION}"
VIAddVersionKey /LANG=${LANG_ENGLISH} "CompanyName" "CodeComparison"
VIAddVersionKey /LANG=${LANG_ENGLISH} "LegalCopyright" "CodeComparison contributors"

LangString RequiresX64 ${LANG_ENGLISH} "This package requires 64-bit Windows."
LangString RequiresX64 ${LANG_SIMPCHINESE} "此安装包需要 64 位 Windows。"
LangString WrongLocation ${LANG_ENGLISH} "Use the existing installation folder, or uninstall the existing preview first."
LangString WrongLocation ${LANG_SIMPCHINESE} "请使用现有安装目录，或先卸载现有的原生预览版。"
LangString NotOwned ${LANG_ENGLISH} "The installation files here do not belong to Compare. Choose another folder."
LangString NotOwned ${LANG_SIMPCHINESE} "此目录中的安装文件不属于 Compare，请选择其他目录。"
LangString NewerInstalled ${LANG_ENGLISH} "A newer preview is installed. Uninstall it before installing an older version."
LangString NewerInstalled ${LANG_SIMPCHINESE} "此目录已安装较新的原生预览版，请先卸载再安装旧版本。"
LangString Unavailable ${LANG_ENGLISH} "The installation directory is not writable or another setup is using it."
LangString Unavailable ${LANG_SIMPCHINESE} "无法写入安装目录，或另一个安装程序正在使用它。"
LangString BusyFiles ${LANG_ENGLISH} "Setup could not change the program files or Start menu shortcut. Close any program using them and retry."
LangString BusyFiles ${LANG_SIMPCHINESE} "无法更改程序文件或开始菜单快捷方式，请关闭占用这些文件的程序后重试。"
LangString RestoreFailed ${LANG_ENGLISH} "Setup stopped. The original files are retained in the staging folder for recovery."
LangString RestoreFailed ${LANG_SIMPCHINESE} "安装操作已停止。原文件保留在暂存目录中，可供恢复。"

Var Stage
Var LegacyInstall
Var PriorVersion
!ifdef CCMP_REGISTER_INSTALLATION
    Var Registered
    Var ShortcutBackup
!endif
Var PublishedApp
Var PublishedUninstaller
Var PublishedMarker
Var RollbackFailed
Var Attempt
Var FileChanged

!macro Fail message
    DetailPrint "${message}"
    MessageBox MB_OK|MB_ICONSTOP "${message}" /SD IDOK
    SetErrorLevel 2
    Abort
!macroend

!macro SetupContext
    ${IfNot} ${RunningX64}
        !insertmacro Fail "$(RequiresX64)"
    ${EndIf}
    SetRegView 64
    SetShellVarContext current
    !ifdef CCMP_TEST_DIR
        ; /D and _?= cannot redirect the test payload.
        StrCpy $INSTDIR "${CCMP_TEST_DIR}"
    !endif
!macroend

Function .onInit
    !insertmacro SetupContext
    !ifndef CCMP_TEST_DIR
        ReadRegStr $Registered HKCU "${REGKEY}" "InstallLocation"
        ${If} $Registered != ""
            StrCpy $INSTDIR "$Registered"
        ${EndIf}
    !endif
FunctionEnd

Function un.onInit
    !insertmacro SetupContext
FunctionEnd

!macro VerifyRegistration
    !ifdef CCMP_REGISTER_INSTALLATION
        ReadRegStr $Registered HKCU "${REGKEY}" "InstallLocation"
        ${If} $Registered != ""
            GetFullPathName $0 "$Registered"
            GetFullPathName $1 "$INSTDIR"
            ${If} $0 != $1
                !insertmacro Fail "$(WrongLocation)"
            ${EndIf}
        ${EndIf}
    !endif
!macroend

!macro OpenStage
    StrCpy $Stage "$INSTDIR\${STAGING}"
    ClearErrors
    CreateDirectory "$INSTDIR"
    ${If} ${Errors}
        !insertmacro Fail "$(Unavailable)"
    ${EndIf}
    ; A successful atomic create owns the staging directory. An existing
    ; directory might belong to another process or contain recovery files.
    System::Call 'kernel32::CreateDirectoryW(w "$Stage", p 0) i .r0'
    ${If} $0 != 1
        !insertmacro Fail "$(Unavailable)"
    ${EndIf}
!macroend

!macro CheckAppIdle file
    ${If} ${FileExists} "$INSTDIR\${file}"
        StrCpy $Attempt 0
        ${Do}
            System::Call 'kernel32::CreateFileW(w "$INSTDIR\${file}", i 0xC0000000, i 0, p 0, i 3, i 0x80, p 0) p .r0'
            ${If} $0 != -1
                System::Call 'kernel32::CloseHandle(p r0)'
                ${ExitDo}
            ${EndIf}
            IntOp $Attempt $Attempt + 1
            ${If} $Attempt >= ${FILE_ATTEMPTS}
                Goto rollback
            ${EndIf}
            Sleep ${FILE_RETRY_MS}
        ${Loop}
    ${EndIf}
!macroend

!macro TryFile action from to
    ; A scanner may briefly have a newly installed or renamed PE open.
    ; Leave persistent locks in place and report failure after the cap.
    StrCpy $FileChanged 0
    StrCpy $Attempt 0
    ${Do}
        ClearErrors
        !if "${action}" == "rename"
            Rename "${from}" "${to}"
        !else
            Delete "${from}"
        !endif
        ${IfNot} ${Errors}
            StrCpy $FileChanged 1
            ${ExitDo}
        ${EndIf}
        IntOp $Attempt $Attempt + 1
        ${If} $Attempt >= ${FILE_ATTEMPTS}
            ${ExitDo}
        ${EndIf}
        Sleep ${FILE_RETRY_MS}
    ${Loop}
!macroend

!macro Backup file
    ${If} ${FileExists} "$INSTDIR\${file}"
        System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\${file}") i .r0'
        IntOp $0 $0 & 0x410
        ${If} $0 != 0
            Goto rollback
        ${EndIf}
        !insertmacro TryFile "rename" "$INSTDIR\${file}" "$Stage\old-${file}"
        ${If} $FileChanged != 1
            Goto rollback
        ${EndIf}
    ${EndIf}
!macroend

!macro Publish file flag
    !insertmacro TryFile "rename" "$Stage\new-${file}" "$INSTDIR\${file}"
    ${If} $FileChanged != 1
        Goto rollback
    ${EndIf}
    StrCpy ${flag} 1
!macroend

!macro Restore file flag
    ${If} ${flag} == 1
        !insertmacro TryFile "delete" "$INSTDIR\${file}" ""
        ${If} $FileChanged != 1
            StrCpy $RollbackFailed 1
        ${EndIf}
    ${EndIf}
    ${If} ${FileExists} "$Stage\old-${file}"
        !insertmacro TryFile "rename" "$Stage\old-${file}" "$INSTDIR\${file}"
        ${If} $FileChanged != 1
            StrCpy $RollbackFailed 1
        ${EndIf}
    ${EndIf}
!macroend

!macro CleanStage
    SetOutPath "$INSTDIR"
    !insertmacro RemoveStageFile "new-${APP}"
    !insertmacro RemoveStageFile "new-${UNINSTALLER}"
    !insertmacro RemoveStageFile "new-${MARKER}"
    !insertmacro RemoveStageFile "old-${LEGACY_APP}"
    !insertmacro RemoveStageFile "old-${APP}"
    !insertmacro RemoveStageFile "old-${UNINSTALLER}"
    !insertmacro RemoveStageFile "old-${MARKER}"
    RMDir "$Stage"
!macroend

!macro RemoveStageFile file
    ${If} ${FileExists} "$Stage\${file}"
        !insertmacro TryFile "delete" "$Stage\${file}" ""
    ${EndIf}
!macroend

!macro Rollback uninstall
    StrCpy $RollbackFailed 0
    !insertmacro Restore "${MARKER}" $PublishedMarker
    !insertmacro Restore "${UNINSTALLER}" $PublishedUninstaller
    !insertmacro Restore "${APP}" $PublishedApp
    !insertmacro Restore "${LEGACY_APP}" 0
    !ifdef CCMP_REGISTER_INSTALLATION
        !if "${uninstall}" == "1"
            ${If} $ShortcutBackup != ""
                !insertmacro TryFile "rename" "$ShortcutBackup" "${SHORTCUT}"
                ${If} $FileChanged != 1
                    StrCpy $RollbackFailed 1
                    DetailPrint "$ShortcutBackup"
                ${EndIf}
            ${EndIf}
        !endif
    !endif
    ${If} $RollbackFailed == 1
        !insertmacro Fail "$(RestoreFailed)"
    ${EndIf}
    !insertmacro CleanStage
    !insertmacro Fail "$(BusyFiles)"
!macroend

!ifdef CCMP_REGISTER_INSTALLATION
Function RemoveLegacyShortcut
    StrCpy $3 "${CCMP_PROGRAMS}\CodeComparison Native Preview.lnk"
    !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
    ${If} $0 P<> 0
        ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
        ${If} $1 P<> 0
            ${IPersistFile::Load} $1 '("$3",0).r2'
            ${If} $2 == 0
                ${IShellLink::GetPath} $0 '(.r4,${NSIS_MAX_STRLEN},0,4).r2'
                ${If} $2 == 0
                ${AndIf} $4 == "$INSTDIR\${LEGACY_APP}"
                    Delete "$3"
                ${EndIf}
            ${EndIf}
            ${IUnknown::Release} $1 ""
        ${EndIf}
        ${IUnknown::Release} $0 ""
    ${EndIf}
FunctionEnd
!endif

Section "Install"
    !insertmacro VerifyRegistration
    !insertmacro OpenStage
    StrCpy $LegacyInstall 0
    StrCpy $PriorVersion ""
    ${If} ${FileExists} "$INSTDIR\${MARKER}"
        ReadINIStr $0 "$INSTDIR\${MARKER}" "Package" "Id"
        StrCmp $0 "${PRODUCT_ID}" 0 not_owned
        ReadINIStr $PriorVersion "$INSTDIR\${MARKER}" "Package" "Version"
        StrCmp $PriorVersion "" not_owned
        ${VersionCompare} "$PriorVersion" "${CCMP_VERSION}" $0
        StrCmp $0 "1" downgrade
        ReadINIStr $0 "$INSTDIR\${MARKER}" "Package" "Executable"
        ${If} $0 == ""
            StrCpy $LegacyInstall 1
            ${If} ${FileExists} "$INSTDIR\${APP}"
                Goto not_owned
            ${EndIf}
        ${EndIf}
    ${ElseIf} ${FileExists} "$INSTDIR\${APP}"
    ${OrIf} ${FileExists} "$INSTDIR\${UNINSTALLER}"
        Goto not_owned
    ${EndIf}

    StrCpy $PublishedApp 0
    StrCpy $PublishedUninstaller 0
    StrCpy $PublishedMarker 0
    SetOutPath "$Stage"
    ClearErrors
    File "/oname=new-${APP}" "${CCMP_EXE}"
    IfErrors rollback
    WriteUninstaller "$Stage\new-${UNINSTALLER}"
    IfErrors rollback
    WriteINIStr "$Stage\new-${MARKER}" "Package" "Id" "${PRODUCT_ID}"
    IfErrors rollback
    WriteINIStr "$Stage\new-${MARKER}" "Package" "Version" "${CCMP_VERSION}"
    IfErrors rollback
    WriteINIStr "$Stage\new-${MARKER}" "Package" "Executable" "${APP}"
    IfErrors rollback
    ${If} $LegacyInstall == 1
        !insertmacro CheckAppIdle "${LEGACY_APP}"
        !insertmacro Backup "${LEGACY_APP}"
    ${EndIf}
    !insertmacro CheckAppIdle "${APP}"
    !insertmacro Backup "${APP}"
    !insertmacro Backup "${UNINSTALLER}"
    !insertmacro Backup "${MARKER}"
    !insertmacro Publish "${APP}" $PublishedApp
    !insertmacro Publish "${UNINSTALLER}" $PublishedUninstaller
    !insertmacro Publish "${MARKER}" $PublishedMarker

    !ifdef CCMP_REGISTER_INSTALLATION
        ClearErrors
        WriteRegStr HKCU "${REGKEY}" "DisplayName" "${PRODUCT}"
        WriteRegStr HKCU "${REGKEY}" "Publisher" "CodeComparison"
        WriteRegStr HKCU "${REGKEY}" "DisplayIcon" '"$INSTDIR\${APP}",0'
        WriteRegStr HKCU "${REGKEY}" "UninstallString" '"$INSTDIR\${UNINSTALLER}"'
        WriteRegStr HKCU "${REGKEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTALLER}" /S'
        WriteRegDWORD HKCU "${REGKEY}" "NoModify" 1
        WriteRegDWORD HKCU "${REGKEY}" "NoRepair" 1
        WriteRegStr HKCU "${REGKEY}" "InstallLocation" "$INSTDIR"
        WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "${CCMP_VERSION}"
        IfErrors registration_failed
        SetOutPath "$INSTDIR"
        ${If} $Registered == ""
        ${OrIf} $PriorVersion == ""
        ${OrIf} $LegacyInstall == 1
            ; Create the first shortcut without replacing a file that another
            ; application or the user already placed in the Start menu.
            InitPluginsDir
            CreateShortcut "$PLUGINSDIR\native-start.lnk" "$INSTDIR\${APP}"
            IfErrors registration_failed
            System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\native-start.lnk", w "${SHORTCUT}", i 1) i .r0'
            StrCmp $0 0 registration_failed
        ${Else}
            CreateShortcut "${SHORTCUT}" "$INSTDIR\${APP}"
            IfErrors registration_failed
        ${EndIf}
    !endif
    !ifdef CCMP_REGISTER_INSTALLATION
        ${If} $LegacyInstall == 1
        ${AndIf} $Registered != ""
            Call RemoveLegacyShortcut
        ${EndIf}
    !endif
    !insertmacro CleanStage
    SetErrorLevel 0
    Goto done

!ifdef CCMP_REGISTER_INSTALLATION
registration_failed:
    ${If} $Registered == ""
        DeleteRegKey HKCU "${REGKEY}"
    ${ElseIf} $PriorVersion != ""
        WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "$PriorVersion"
        ${If} $LegacyInstall == 1
            WriteRegStr HKCU "${REGKEY}" "DisplayName" "CodeComparison Native Preview"
            WriteRegStr HKCU "${REGKEY}" "DisplayIcon" '"$INSTDIR\${LEGACY_APP}",0'
        ${EndIf}
    ${EndIf}
!endif
rollback:
    !insertmacro Rollback 0
not_owned:
    !insertmacro CleanStage
    !insertmacro Fail "$(NotOwned)"
downgrade:
    !insertmacro CleanStage
    !insertmacro Fail "$(NewerInstalled)"
done:
SectionEnd

Section "Uninstall"
    !insertmacro VerifyRegistration
    !insertmacro OpenStage
    ReadINIStr $0 "$INSTDIR\${MARKER}" "Package" "Id"
    ${If} $0 != "${PRODUCT_ID}"
        !insertmacro CleanStage
        !insertmacro Fail "$(NotOwned)"
    ${EndIf}
    StrCpy $PublishedApp 0
    StrCpy $PublishedUninstaller 0
    StrCpy $PublishedMarker 0
    !ifdef CCMP_REGISTER_INSTALLATION
        StrCpy $ShortcutBackup ""
    !endif
    !insertmacro CheckAppIdle "${APP}"
    !insertmacro Backup "${APP}"
    !insertmacro Backup "${UNINSTALLER}"
    !insertmacro Backup "${MARKER}"
    !ifdef CCMP_REGISTER_INSTALLATION
        ${If} ${FileExists} "${SHORTCUT}"
            System::Call 'kernel32::GetFileAttributesW(w "${SHORTCUT}") i .r0'
            IntOp $0 $0 & 0x410
            ${If} $0 != 0
                Goto rollback
            ${EndIf}
            ; The Start menu and the installation may be on different
            ; volumes. Rename beside the shortcut so it stays recoverable.
            ClearErrors
            GetTempFileName $0 "${CCMP_PROGRAMS}"
            IfErrors rollback
            !insertmacro TryFile "delete" "$0" ""
            ${If} $FileChanged != 1
                Goto rollback
            ${EndIf}
            !insertmacro TryFile "rename" "${SHORTCUT}" "$0"
            ${If} $FileChanged != 1
                Goto rollback
            ${EndIf}
            StrCpy $ShortcutBackup "$0"
        ${EndIf}
        ${If} $Registered != ""
            ClearErrors
            DeleteRegKey HKCU "${REGKEY}"
            IfErrors rollback
        ${EndIf}
        ${If} $ShortcutBackup != ""
            !insertmacro TryFile "delete" "$ShortcutBackup" ""
            ${If} $FileChanged != 1
                DetailPrint "$ShortcutBackup"
            ${EndIf}
        ${EndIf}
    !endif
    !insertmacro CleanStage
    SetOutPath "$TEMP"
    RMDir "$INSTDIR"
    SetErrorLevel 0
    Goto done
rollback:
    !insertmacro Rollback 1
done:
SectionEnd
