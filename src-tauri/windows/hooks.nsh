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
; 1 kalau versi lama ikut autostart Windows.
Var GogoAutostart

!macro NSIS_HOOK_PREINSTALL
  StrCpy $GogoMigrasi 0
  StrCpy $GogoDesktop 0
  StrCpy $GogoAutostart 0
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
  ; Tolak path UNC (\\server\...) atau path relatif tanpa huruf drive (X:\...).
  StrCpy $R2 $R0 2
  StrCmp $R2 "\\" jarvis_lama_selesai
  StrCpy $R2 $R0 2 1
  StrCmp $R2 ":\" 0 jarvis_lama_selesai
  IfFileExists "$R0\uninstall.exe" 0 jarvis_lama_selesai

  DetailPrint "Mencopot versi lama (Jarvis) di $R0"
  ; Catat dulu sebelum uninstaller lama menghapusnya.
  IfFileExists "$DESKTOP\Jarvis.lnk" 0 +2
    StrCpy $GogoDesktop 1
  ClearErrors
  ReadRegStr $R2 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Jarvis"
  ${If} ${Errors}
  ${OrIf} $R2 == ""
    StrCpy $GogoAutostart 0
  ${Else}
    StrCpy $GogoAutostart 1
  ${EndIf}

  ; _?= menjalankan uninstaller di tempat supaya ExecWait benar-benar menunggu.
  ClearErrors
  ExecWait '"$R0\uninstall.exe" /S _?=$R0' $R2
  ${If} ${Errors}
  ${OrIf} $R2 <> 0
    ; Gagal: biarkan instalasi lama utuh (uninstall.exe tetap ada) supaya masih bisa dicopot manual.
    DetailPrint "Gagal mencopot versi lama (kode $R2), dibiarkan terpasang"
    StrCpy $GogoDesktop 0
    StrCpy $GogoAutostart 0
    Goto jarvis_lama_selesai
  ${EndIf}

  StrCpy $GogoMigrasi 1
  Delete "$R0\uninstall.exe"
  RMDir "$R0"
  ; Uninstaller lama biasanya sudah menghapusnya; pastikan exe lama tidak ikut autostart.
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
    ; Ganti entri autostart "Jarvis" yang sudah dihapus dengan entri baru, sama seperti
    ; yang ditulis tauri-plugin-autostart (nama = productName, argumen --tray).
    ${If} $GogoAutostart = 1
      WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" '"$INSTDIR\${MAINBINARYNAME}.exe" --tray'
    ${EndIf}
  ${EndIf}
!macroend
