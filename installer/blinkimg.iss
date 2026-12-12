#ifndef Version
  #define Version "0.1.0"
#endif

[Setup]
AppId={{7E2B4C1A-93D5-4F0E-8B6A-2C51D7A9E340}
AppName=BlinkImg
AppVersion={#Version}
AppPublisher=Rohit (rohvynx7)
DefaultDirName={autopf}\BlinkImg
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
LicenseFile=..\LICENSE
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\blinkimg.exe
OutputDir=..\dist
OutputBaseFilename=BlinkImg-Setup
Compression=lzma2
SolidCompression=yes

[Files]
Source: "..\target\release\blinkimg.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\BlinkImg"; Filename: "{app}\blinkimg.exe"

[Registry]
Root: HKA; Subkey: "Software\Classes\BlinkImg.Image"; ValueType: string; ValueData: "Image"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\BlinkImg.Image\DefaultIcon"; ValueType: string; ValueData: "{app}\blinkimg.exe,0"
Root: HKA; Subkey: "Software\Classes\BlinkImg.Image\shell\open"; ValueType: string; ValueName: "MultiSelectModel"; ValueData: "Player"
Root: HKA; Subkey: "Software\Classes\BlinkImg.Image\shell\open\command"; ValueType: string; ValueData: """{app}\blinkimg.exe"" ""%1"""
Root: HKA; Subkey: "Software\BlinkImg"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\BlinkImg\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "BlinkImg"
Root: HKA; Subkey: "Software\BlinkImg\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Photo viewer"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "BlinkImg"; ValueData: "Software\BlinkImg\Capabilities"; Flags: uninsdeletevalue
#define Ext(str ext) \
  'Root: HKA; Subkey: "Software\Classes\.' + ext + '\OpenWithProgids"; ValueType: string; ValueName: "BlinkImg.Image"; ValueData: ""; Flags: uninsdeletevalue' + NewLine + \
  'Root: HKA; Subkey: "Software\BlinkImg\Capabilities\FileAssociations"; ValueType: string; ValueName: ".' + ext + '"; ValueData: "BlinkImg.Image"'
#emit Ext("jpg")
#emit Ext("jpeg")
#emit Ext("jfif")
#emit Ext("png")
#emit Ext("webp")
#emit Ext("gif")
#emit Ext("bmp")
#emit Ext("tif")
#emit Ext("tiff")
#emit Ext("avif")
#emit Ext("heic")
#emit Ext("heif")

[Run]
Filename: "{app}\blinkimg.exe"; Description: "Start BlinkImg"; Flags: nowait postinstall skipifsilent
