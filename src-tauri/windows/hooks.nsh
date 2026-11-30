; Hook installer NSIS GogoJarvis.
;
; Sebelum versi ini aplikasinya bernama "Jarvis" (productName). Karena folder pasang,
; entri Apps & Features, shortcut, dan entri autostart diberi nama sesuai productName,
; installer GogoJarvis akan memasang di samping versi lama. Hook ini mencopot versi
; "Jarvis" lama secara diam-diam lebih dulu. Data pengguna (pengaturan, riwayat, API key)
; disimpan per identifier `id.gogojarvis.app`, jadi tidak ikut terhapus: uninstaller
; lama hanya menghapus data kalau diberi /DELETEAPPDATA.

; 1 kalau versi "Jarvis" lama dicopot oleh hook ini.
Var GogoMigrasi
; 1 kalau versi lama punya shortcut di desktop.
Var GogoDesktop

!macro NSIS_HOOK_PREINSTALL
  StrCpy $GogoMigrasi 0
  StrCpy $GogoDesktop 0
  Push $R0
  Push $R1
  Push $R2

  ReadRegStr $R0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Jarvis" "InstallLocation"
  ReadRegStr $R1 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Jarvis" "Publisher"

  ; Hanya copot "Jarvis" milik proyek ini (publisher lama: bawaan identifier, ajimikoo, GogoJarvis).
  ; StrCmp tidak peka huruf besar/kecil, jadi "gogojarvis" juga cocok dengan "GogoJarvis".
  StrCmp $R1 "gogojarvis" jarvis_lama_cocok
  StrCmp $R1 "ajimikoo" jarvis_lama_cocok
  Goto jarvis_lama_selesai

  jarvis_lama_cocok:
  ; InstallLocation disimpan dengan tanda kutip: buang kutip di awal dan akhir.
  StrCpy $R2 $R0 1
  StrCmp $R2 '"' 0 +2
    StrCpy $R0 $R0 -1 1
  StrCmp $R0 "" jarvis_lama_selesai
  IfFileExists "$R0\uninstall.exe" 0 jarvis_lama_selesai

  DetailPrint "Mencopot versi lama (Jarvis) di $R0"
  StrCpy $GogoMigrasi 1
  IfFileExists "$DESKTOP\Jarvis.lnk" 0 +2
    StrCpy $GogoDesktop 1
  ; _?= menjalankan uninstaller di tempat supaya ExecWait benar-benar menunggu.
  ExecWait '"$R0\uninstall.exe" /S _?=$R0'
  Delete "$R0\uninstall.exe"
  RMDir "$R0"
  ; Jaga-jaga kalau uninstaller lama gagal: jangan biarkan autostart menjalankan exe lama.
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Jarvis"

  jarvis_lama_selesai:
  Pop $R2
  Pop $R1
  Pop $R0
!macroend

; Update otomatis berjalan dengan /UPDATE, dan dalam mode itu installer Tauri tidak membuat
; shortcut baru. Uninstaller lama sudah menghapus shortcut "Jarvis", jadi buat penggantinya.
!macro NSIS_HOOK_POSTINSTALL
  ${If} $GogoMigrasi = 1
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !ifmacrodef SetLnkAppUserModelId
      !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    !endif
    ${If} $GogoDesktop = 1
      CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !ifmacrodef SetLnkAppUserModelId
        !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
      !endif
    ${EndIf}
  ${EndIf}
!macroend
