@echo off
rem Double click: compiles the app with and without OCR, then its installer,
rem in target\installer. It needs Rust, the Visual Studio Build Tools, Inno
rem Setup 6, and onnxruntime.dll in target\release (README.md says where to
rem get it).
setlocal
cd /d "%~dp0..\.."

if not exist target\release\onnxruntime.dll (
    echo target\release\onnxruntime.dll is missing: README.md says where to get it.
    goto failed
)

set "BUILD=cargo +stable-x86_64-pc-windows-msvc build --release --locked"
%BUILD% || goto failed
%BUILD% --no-default-features --target-dir target\noocr || goto failed

rem The Visual C++ DLLs come with the Build Tools.
set "PATH=%PATH%;%ProgramFiles(x86)%\Microsoft Visual Studio\Installer"
set "REDIST="
for /f "delims=" %%f in ('vswhere -latest -products * -find VC\Redist\MSVC\*\x64\*.CRT\vcruntime140.dll') do set "REDIST=%%~dpf."
if not defined REDIST (
    echo The Visual C++ DLLs are missing: install the Visual Studio Build Tools.
    goto failed
)

set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
"%ISCC%" /Q "/DRedist=%REDIST%" packaging\windows\openscribble.iss || goto failed

echo.
echo Done:
dir /b target\installer
pause
exit /b 0

:failed
echo.
echo FAILED: see the messages above.
pause
exit /b 1
