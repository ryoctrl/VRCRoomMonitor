; インストーラに足す処理（tauri.conf.json の bundle.windows.nsis.installerHooks）。
;
; 0.3.1 までは「VRChat Room Monitor」という名前で、%LOCALAPPDATA%\VRChat Room Monitor に入る。
; 名前を変えるとインストール先とアンインストールの登録名も変わり、Tauri の標準の処理は古い版に気づかない。
; そこで新しい版を入れたあとに、古い版のショートカットを新しい版へ付け替え、古い版をアンインストールする。
; 設定（%APPDATA%\com.ryoctrl.vrchatroommonitor）は identifier を変えていないので、そのまま引き継がれる。
;
; 動作確認で別の名前の版を対象にするときは、この 2 つを先に定義してからこのファイルを読み込む。
!ifndef OLD_PRODUCTNAME
  !define OLD_PRODUCTNAME "VRChat Room Monitor"
!endif
!ifndef OLD_MAINBINARYNAME
  !define OLD_MAINBINARYNAME "VRChatRoomMonitor"
!endif

!define OLD_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLD_PRODUCTNAME}"
!define OLD_TASKBAR_PIN "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\${OLD_PRODUCTNAME}.lnk"

; 古い版の exe を指すショートカットを、新しい名前に変えて新しい exe に向ける。
; 新しい名前のショートカットがもうあれば、古い方を消す。$R5 が古い exe、$R6 が新しい exe。
!macro VRCRM_MoveOldShortcut old new
  !insertmacro IsShortcutTarget "${old}" "$R5"
  Pop $0
  ${If} $0 = 1
    ${If} ${FileExists} "${new}"
      Delete "${old}"
    ${Else}
      Rename "${old}" "${new}"
      !insertmacro SetShortcutTarget "${new}" "$R6"
      !insertmacro SetLnkAppUserModelId "${new}"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ReadRegStr $R9 HKCU "${OLD_UNINSTKEY}" "UninstallString"
  ${If} $R9 != ""
    ; 古い版のフォルダ。登録の値は引用符で囲まれているので外す
    ReadRegStr $R8 HKCU "${OLD_UNINSTKEY}" "InstallLocation"
    StrCpy $0 $R8 1
    ${If} $0 == '"'
      StrCpy $R8 $R8 -1 1
    ${EndIf}
    StrCpy $R5 "$R8\${OLD_MAINBINARYNAME}.exe"
    StrCpy $R6 "$INSTDIR\${MAINBINARYNAME}.exe"

    ; 更新のときは Tauri が新しいショートカットを作らないので、古いものを付け替えて残す。
    ; 付け替えておくと、古い版のアンインストーラはそれを古い版のものと見なさず、消さない
    !insertmacro VRCRM_MoveOldShortcut "$SMPROGRAMS\${OLD_PRODUCTNAME}.lnk" "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    !insertmacro VRCRM_MoveOldShortcut "$DESKTOP\${OLD_PRODUCTNAME}.lnk" "$DESKTOP\${PRODUCTNAME}.lnk"
    ; タスクバーのピン留めは、ファイル名を変えずに向き先だけ変える
    !insertmacro IsShortcutTarget "${OLD_TASKBAR_PIN}" "$R5"
    Pop $0
    ${If} $0 = 1
      !insertmacro SetShortcutTarget "${OLD_TASKBAR_PIN}" "$R6"
    ${EndIf}

    ${If} $R8 == $INSTDIR
      ; 古い版と同じフォルダに入れた場合、古い版のアンインストーラは新しい版の
      ; アンインストーラで上書き済みなので使わず、古い名前の exe と登録だけを消す
      Delete "$R8\${OLD_MAINBINARYNAME}.exe"
      Delete "$R8\${OLD_MAINBINARYNAME}-Tailscale.exe"
      DeleteRegKey HKCU "${OLD_UNINSTKEY}"
      DeleteRegKey HKCU "Software\${MANUFACTURER}\${OLD_PRODUCTNAME}"
    ${ElseIf} ${FileExists} "$R8\uninstall.exe"
      ; 古い版のアンインストーラを画面なしで動かす。_?= を付けるとその場で動き、終わるまで待てる。
      ; 画面を出さないので「アプリのデータを削除」は選ばれず、設定は残る
      StrCpy $0 1
      ClearErrors
      ExecWait '"$R8\uninstall.exe" /S _?=$R8' $0
      ${IfNot} ${Errors}
      ${AndIf} $0 = 0
        ; _?= で動かしたアンインストーラは自分自身とフォルダを消せないので、ここで消す
        Delete "$R8\uninstall.exe"
        RMDir "$R8"
        DeleteRegKey HKCU "Software\${MANUFACTURER}\${OLD_PRODUCTNAME}"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
