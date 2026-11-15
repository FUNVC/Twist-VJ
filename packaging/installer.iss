; 試作版のインストーラー(Inno Setup 6)。build_dist.sh が dist フォルダを作ったあとにコンパイルする。
#define AppVer GetEnv("VJ_DIST_VERSION")
[Setup]
AppId={{6B1C0E0A-5D0B-4C39-9B55-6F6A1E0D2A11}
AppName=VJ Preview
AppVersion={#AppVer}
AppPublisher=usamimi39
DefaultDirName={autopf}\VJ Preview
DefaultGroupName=VJ Preview
PrivilegesRequired=lowest
OutputBaseFilename=vj-preview-setup-{#AppVer}
OutputDir={#GetEnv("VJ_DIST_OUT")}
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
LicenseFile=LICENSE.txt

[Languages]
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[Files]
Source: "*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
#if GetEnv("VJ_HAS_APP") == "1"
; UI つきの版(008)。app.exe がエンジン(player.exe)と照合(matcher-live.exe)を起動する
Name: "{group}\VJ"; Filename: "{app}\app.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\VJ"; Filename: "{app}\app.exe"; WorkingDir: "{app}"
Name: "{group}\VJ Preview(UI なしの試作版)"; Filename: "{app}\start.cmd"; WorkingDir: "{app}"
Name: "{group}\VJ Preview(UI なし・設定し直す)"; Filename: "{app}\start.cmd"; Parameters: "-Setup"; WorkingDir: "{app}"
#else
Name: "{group}\VJ Preview"; Filename: "{app}\start.cmd"; WorkingDir: "{app}"
Name: "{group}\VJ Preview(設定し直す)"; Filename: "{app}\start.cmd"; Parameters: "-Setup"; WorkingDir: "{app}"
Name: "{autodesktop}\VJ Preview"; Filename: "{app}\start.cmd"; WorkingDir: "{app}"
#endif

[Run]
#if GetEnv("VJ_HAS_APP") == "1"
Filename: "{app}\app.exe"; Description: "いますぐ起動する"; Flags: postinstall nowait skipifsilent unchecked
#else
Filename: "{app}\start.cmd"; Description: "いますぐ起動する"; Flags: postinstall nowait skipifsilent unchecked
#endif
