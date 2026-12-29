; DA-DB Windows 설치 파일(#113). scripts/package.ps1이 값을 넘겨 만든다. 직접 만들 때도 그 스크립트를 쓴다.
; 한글이 깨지지 않게 이 파일은 BOM이 있는 UTF-8로 둔다.

#ifndef AppVersion
  #error scripts/package.ps1로 만든다(AppVersion이 없다)
#endif

[Setup]
; 이 값이 같아야 새 판이 앞 판 위에 설치된다. 바꾸지 않는다.
AppId={{7C2E1B5A-3F0D-4B8E-9A54-D1C6A8E0F273}
AppName=DA-DB
AppVersion={#AppVersion}
AppVerName=DA-DB {#AppVersion}
VersionInfoVersion={#AppVersionNumbers}
UninstallDisplayName=DA-DB
UninstallDisplayIcon={app}\DA-DB.exe
SetupIconFile={#IconFile}
OutputDir={#OutDir}
OutputBaseFilename={#OutName}

; 사용자마다 설치한다. 관리자 권한을 묻지 않는다({autopf}는 %LOCALAPPDATA%\Programs가 된다).
PrivilegesRequired=lowest
DefaultDirName={autopf}\DA-DB
DisableProgramGroupPage=yes
DisableDirPage=auto

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 1903부터 받는다. 더 앞 판은 확인하지 않아 막는다.
MinVersion=10.0.18362

; 앱이 떠 있으면 설치와 제거를 멈추고 닫아 달라고 한다(이름은 crates/app/src/main.rs의 RUNNING_MUTEX). 설치 프로그램이 대신
; 닫게 하지 않는다. 그러면 앱이 묻지 않고 끝나 커밋하지 않은 트랜잭션을 잃는다.
AppMutex=DA-DB-running
CloseApplications=no

; Windows 표시 언어로 고르고 묻지 않는다. 한국어가 아니면 첫 언어(영어)다. 앱의 처음 언어와 같은 규칙이다(#152).
ShowLanguageDialog=no
LanguageDetectionMethod=uilanguage

WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"

[CustomMessages]
english.Removed=DA-DB was removed.%n%nYour connection list and settings were kept. They will be used if you install DA-DB again.%n%1%n%nSaved passwords were kept in Windows Credential Manager.
korean.Removed=DA-DB를 제거했습니다.%n%n연결 목록과 설정은 남아 있습니다. 다시 설치하면 그대로 쓸 수 있습니다.%n%1%n%n저장한 비밀번호는 Windows 자격 증명 관리자에 남아 있습니다.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#ExeFile}"; DestDir: "{app}"; DestName: "DA-DB.exe"; Flags: ignoreversion
; DuckDB에 처음 연결할 때 실행 파일 옆에서 부른다(#186).
Source: "{#DuckDbFile}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#TextDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#TextDir}\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\DA-DB"; Filename: "{app}\DA-DB.exe"
Name: "{autodesktop}\DA-DB"; Filename: "{app}\DA-DB.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\DA-DB.exe"; Description: "{cm:LaunchProgram,DA-DB}"; Flags: nowait postinstall skipifsilent

[Code]
{ 제거해도 연결 목록, 설정, 비밀번호는 남긴다. 지우면 되돌릴 수 없고, 다시 설치하면 그대로 쓸 수 있다. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent then
    MsgBox(FmtMessage(CustomMessage('Removed'), [ExpandConstant('{userappdata}\DA-DB')]),
      mbInformation, MB_OK);
end;
