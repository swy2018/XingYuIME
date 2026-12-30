cmake_minimum_required(VERSION 3.24)
project(XingYuWindows LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

if(MSVC)
    add_compile_options(/utf-8 /W4 /permissive- /EHsc)
    add_compile_definitions(UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
endif()

set(XINGYU_FFI_INCLUDE "${CMAKE_SOURCE_DIR}/../../core/xingyu-ffi/include")
set(XINGYU_COMMON_INCLUDE "${CMAKE_SOURCE_DIR}/common")

# 1. XingYuServer.exe — Clean-room Direct2D/DirectWrite Candidate Bar + Floating Status Bar + IPC v2 Host
add_executable(XingYuServer WIN32
    XingYuServer/src/main.cpp
    XingYuServer/src/candidate_window.cpp
    XingYuServer/src/floating_bar.cpp
    XingYuServer/src/pipe_server.cpp
    XingYuServer/src/XingYuServer.rc
)
target_include_directories(XingYuServer PRIVATE
    "${XINGYU_FFI_INCLUDE}"
    "${XINGYU_COMMON_INCLUDE}"
    "${CMAKE_SOURCE_DIR}/XingYuServer/src"
)
target_link_libraries(XingYuServer PRIVATE
    d2d1 dwrite d3d11 dxgi dcomp dwmapi shell32 shlwapi user32 gdi32 ole32 oleaut32 advapi32 userenv
)

# 2. XingYuTSF.dll — Permanent Thin COM TSF Shim Proxy (registered once via regsvr32; hot-swaps XingYuTSFCore*.dll live!)
add_library(XingYuTSF SHARED
    XingYuTSF/src/dllmain.cpp
    XingYuTSF/src/shim_service.cpp
    XingYuTSF/src/XingYuTSF.def
)
target_include_directories(XingYuTSF PRIVATE
    "${XINGYU_COMMON_INCLUDE}"
    "${CMAKE_SOURCE_DIR}/XingYuTSF/src"
)
target_link_libraries(XingYuTSF PRIVATE
    ole32 oleaut32 uuid advapi32 user32
)

# 3. XingYuTSFCore.dll — Hot-Swappable TSF Client Engine (Pure TestKey/KeyDown split + UI-Less for DX games + Win11 LangBar)
add_library(XingYuTSFCore SHARED
    XingYuTSF/src/core_dllmain.cpp
    XingYuTSF/src/tsf_service.cpp
    XingYuTSF/src/ui_elements.cpp
    XingYuTSF/src/XingYuTSFCore.def
)
target_include_directories(XingYuTSFCore PRIVATE
    "${XINGYU_COMMON_INCLUDE}"
    "${CMAKE_SOURCE_DIR}/XingYuTSF/src"
)
target_link_libraries(XingYuTSFCore PRIVATE
    ole32 oleaut32 uuid advapi32 user32 gdi32
)
