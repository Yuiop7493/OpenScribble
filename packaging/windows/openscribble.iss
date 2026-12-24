; The installer for Windows, for Inno Setup 6. build-installer.bat compiles the
; app and then this.
;
; The program goes in %LOCALAPPDATA%\Programs\OpenScribble, so it needs no
; administrator. What the app writes is elsewhere (see src/paths.rs): updating
; or removing the program never touches a note.

#ifndef Redist
  #error Give the folder of the Visual C++ DLLs with /DRedist=...
#endif
#define Root SourcePath + "..\.."
#define Version ReadIni(Root + "\Cargo.toml", "package", "version")

[Setup]
; Never change it: it tells Windows that a new version replaces the old one.
AppId={{751315AA-4C5A-47A3-A8FA-B91173DE7D59}
AppName=OpenScribble
AppVersion={#Version}
AppPublisher=Yuiop7493
AppPublisherURL=https://github.com/Yuiop7493/OpenScribble
UninstallDisplayName=OpenScribble
UninstallDisplayIcon={app}\openscribble.ico
; The button "Change" in the Control Panel: for a forgotten password, it opens
; the screen that deletes the locked notes. Windows has a button "Repair" too,
; but only for programs installed by an MSI package.
AppModifyPath="{app}\openscribble.exe" --repair
DefaultDirName={autopf}\OpenScribble
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile={#Root}\assets\openscribble.ico
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
VersionInfoVersion={#Version}
OutputDir={#Root}\target\installer
OutputBaseFilename=OpenScribble-{#Version}-setup

; The language of Windows, as the app does; it asks only if it's another one.
ShowLanguageDialog=auto

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"

[CustomMessages]
en.Ocr=Install OCR (so the app can read the text in photos)
it.Ocr=Installa l'OCR (possibilità di leggere il testo nelle foto)

[Tasks]
Name: "ocr"; Description: "{cm:Ocr}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[InstallDelete]
; From an earlier installation with OCR.
Type: files; Name: "{app}\onnxruntime.dll"; Tasks: not ocr

[Files]
Source: "{#Root}\target\release\openscribble.exe"; DestDir: "{app}"; Flags: ignoreversion; Tasks: ocr
Source: "{#Root}\target\release\onnxruntime.dll"; DestDir: "{app}"; Flags: ignoreversion; Tasks: ocr
Source: "{#Root}\target\noocr\release\openscribble.exe"; DestDir: "{app}"; Flags: ignoreversion; Tasks: not ocr
Source: "{#Root}\assets\openscribble.ico"; DestDir: "{app}"; Flags: ignoreversion
; The app needs the first, ONNX Runtime all of them.
Source: "{#Redist}\vcruntime140.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Redist}\vcruntime140_1.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Redist}\msvcp140.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Redist}\msvcp140_1.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}\licenses"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#Root}\assets\fonts\LICENSE-*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "LICENSE-onnxruntime.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\OpenScribble"; Filename: "{app}\openscribble.exe"; IconFilename: "{app}\openscribble.ico"
Name: "{autodesktop}\OpenScribble"; Filename: "{app}\openscribble.exe"; IconFilename: "{app}\openscribble.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\openscribble.exe"; Description: "{cm:LaunchProgram,OpenScribble}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Only what can be downloaded or chosen again: locked notes stay, as the
; others in Documents do.
Type: filesandordirs; Name: "{localappdata}\OpenScribble\models"
Type: filesandordirs; Name: "{localappdata}\OpenScribble\fonts"
Type: files; Name: "{localappdata}\OpenScribble\settings.txt"
Type: dirifempty; Name: "{localappdata}\OpenScribble"
