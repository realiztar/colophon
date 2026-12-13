; Colophon's installer for Windows, built with Inno Setup 6:
;   iscc /DVersion=0.1.30 /DSource=out\colophon-windows /DOutput=out tools\windows\colophon.iss
; A classic wizard: welcome, folder, shortcuts, install, finish with "Open
; Colophon". It installs for the current user by default, with no
; administrator rights, and offers all users. The app updates itself by
; running a newer Setup.exe with /VERYSILENT, which keeps the folder.

#ifndef Version
  #define Version "0.1.0"
#endif
#ifndef Source
  #define Source "..\..\out\colophon-windows"
#endif
#ifndef Output
  #define Output "..\..\out"
#endif
#define Exe "colophon.exe"

[Setup]
; Never change the AppId: Windows knows the installed app by it.
AppId={{E93A0379-C586-4B5C-B304-4EBD991CF646}
AppName=Colophon
AppVersion={#Version}
AppVerName=Colophon {#Version}
AppPublisher=Colophon
AppPublisherURL=https://github.com/realiztar/colophon
AppSupportURL=https://github.com/realiztar/colophon
AppUpdatesURL=https://github.com/realiztar/colophon/releases
VersionInfoVersion={#Version}
VersionInfoProductName=Colophon
VersionInfoDescription=Colophon installer
DefaultDirName={autopf}\Colophon
DefaultGroupName=Colophon
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
UsePreviousAppDir=yes
UsePreviousPrivileges=yes
CloseApplications=yes
RestartApplications=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
WizardImageFile=images\tall-100.bmp,images\tall-200.bmp
WizardSmallImageFile=images\small-100.bmp,images\small-200.bmp
WizardImageStretch=yes
SetupIconFile=..\..\assets\icon\colophon.ico
UninstallDisplayIcon={app}\{#Exe}
UninstallDisplayName=Colophon
OutputDir={#Output}
OutputBaseFilename=Colophon-Setup
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
es.Open=Abrir Colophon
en.Open=Open Colophon

[Messages]
es.WelcomeLabel2=Esto instala Colophon {#Version}, tu biblioteca y lector de libros digitales.%n%nEs una versión de prueba de la Fase 0.
en.WelcomeLabel2=This installs Colophon {#Version}, your library and reader for ebooks.%n%nIt is a Phase 0 test build.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
; The test build's books and notes stay out: people bring their own books.
Source: "{#Source}\*"; DestDir: "{app}"; Excludes: "books\*,LEEME.txt"; Flags: ignoreversion recursesubdirs createallsubdirs

[InstallDelete]
; What earlier test versions installed.
Type: files; Name: "{app}\colophon-spike-slint.exe"
Type: files; Name: "{app}\LEEME.txt"
Type: filesandordirs; Name: "{app}\books"

[Icons]
Name: "{autoprograms}\Colophon"; Filename: "{app}\{#Exe}"
Name: "{autodesktop}\Colophon"; Filename: "{app}\{#Exe}"; Tasks: desktopicon

[Run]
; Also after a silent update, so that the app comes back.
Filename: "{app}\{#Exe}"; Description: "{cm:Open}"; Flags: nowait postinstall

[UninstallDelete]
; What the app leaves beside itself; the user's books and settings live
; elsewhere and stay.
Type: files; Name: "{app}\colophon.log"
