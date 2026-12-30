@echo off
rem Run cargo inside an MSVC environment.
rem On this machine Visual Studio BuildTools is not registered with the VS Installer,
rem so rustc cannot auto-detect MSVC and falls back to the GNU link.exe shipped with
rem Git Bash, which fails to link. vcvars64.bat provides the correct toolchain.
rem Keep this file ASCII-only: cmd.exe reads it in the ANSI code page.
setlocal
pushd "%~dp0.."

if not defined VCINSTALLDIR (
  for %%P in (
    "%ProgramFiles(x86)%\Microsoft Visual Studio\2022\BuildTools"
    "%ProgramFiles%\Microsoft Visual Studio\2022\BuildTools"
    "%ProgramFiles%\Microsoft Visual Studio\2022\Community"
    "%ProgramFiles%\Microsoft Visual Studio\2022\Professional"
    "%ProgramFiles%\Microsoft Visual Studio\2022\Enterprise"
  ) do (
    if exist "%%~P\VC\Auxiliary\Build\vcvars64.bat" (
      call "%%~P\VC\Auxiliary\Build\vcvars64.bat" >nul
      goto :run
    )
  )
  echo [quillbox] vcvars64.bat not found. Install Visual Studio C++ Build Tools. 1>&2
  popd
  exit /b 1
)

:run
cargo %*
set "CODE=%ERRORLEVEL%"
popd
exit /b %CODE%
