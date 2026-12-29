# Candidate only. The parent must supply the independently held toolchain projection.
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR AMD64)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
cmake_path(GET CMAKE_CURRENT_LIST_DIR PARENT_PATH _ps_root)

set(_ps_vc_bin "${_ps_root}/vc/bin")
set(_ps_sdk_bin "${_ps_root}/sdk/bin")
set(_ps_tools
  "${_ps_vc_bin}/cl.exe" "${_ps_vc_bin}/link.exe" "${_ps_vc_bin}/lib.exe"
  "${_ps_sdk_bin}/rc.exe" "${_ps_sdk_bin}/mt.exe")
set(_ps_include_dirs "${_ps_root}/vc/include" "${_ps_root}/sdk/include/ucrt"
  "${_ps_root}/sdk/include/shared" "${_ps_root}/sdk/include/um"
  "${_ps_root}/sdk/include/winrt" "${_ps_root}/sdk/include/cppwinrt")
set(_ps_lib_dirs "${_ps_root}/vc/lib/x64" "${_ps_root}/sdk/lib/ucrt/x64"
  "${_ps_root}/sdk/lib/um/x64")
foreach(_ps_required IN LISTS _ps_tools _ps_include_dirs _ps_lib_dirs)
  if(NOT EXISTS "${_ps_required}")
    message(FATAL_ERROR "Required reviewed x64 toolchain leaf missing: ${_ps_required}")
  endif()
endforeach()

set(CMAKE_C_COMPILER "${_ps_vc_bin}/cl.exe" CACHE FILEPATH "" FORCE)
set(CMAKE_CXX_COMPILER "${_ps_vc_bin}/cl.exe" CACHE FILEPATH "" FORCE)
set(CMAKE_LINKER "${_ps_vc_bin}/link.exe" CACHE FILEPATH "" FORCE)
set(CMAKE_AR "${_ps_vc_bin}/lib.exe" CACHE FILEPATH "" FORCE)
set(CMAKE_RC_COMPILER "${_ps_sdk_bin}/rc.exe" CACHE FILEPATH "" FORCE)
set(CMAKE_MT "${_ps_sdk_bin}/mt.exe" CACHE FILEPATH "" FORCE)
set(CMAKE_C_STANDARD_INCLUDE_DIRECTORIES "${_ps_include_dirs}")
set(CMAKE_CXX_STANDARD_INCLUDE_DIRECTORIES "${_ps_include_dirs}")
set(CMAKE_C_STANDARD_LINK_DIRECTORIES "${_ps_lib_dirs}")
set(CMAKE_CXX_STANDARD_LINK_DIRECTORIES "${_ps_lib_dirs}")
set(ENV{INCLUDE} "${_ps_include_dirs}")
set(ENV{LIB} "${_ps_lib_dirs}")
set(ENV{LIBPATH} "")
