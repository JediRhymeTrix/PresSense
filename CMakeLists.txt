cmake_minimum_required(VERSION 3.25)
project(PresSense VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
find_package(Threads REQUIRED)
if(MSVC)
  set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
elseif(MINGW)
  add_link_options(-static)
endif()

function(strict_warnings target)
  if(MSVC)
    target_compile_options(${target} PRIVATE /W4 /permissive- /WX)
  else()
    target_compile_options(${target} PRIVATE -Wall -Wextra -Wpedantic -Werror)
  endif()
endfunction()

add_library(presence src/presence.cpp src/effects.cpp src/display_groups.cpp src/presence_actions.cpp src/camera_presence.cpp)
target_include_directories(presence PUBLIC src)
strict_warnings(presence)
if(UNIX)
  target_sources(presence PRIVATE src/posix_serial.cpp)
endif()

add_executable(pressense src/main.cpp src/presets.cpp)
target_link_libraries(pressense PRIVATE presence Threads::Threads)
strict_warnings(pressense)
if(WIN32)
  target_sources(pressense PRIVATE src/windows.cpp src/camera_windows.cpp)
  target_compile_definitions(pressense PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense PRIVATE user32 gdi32 wtsapi32 dxva2 shell32)
  set(PRESSENSE_CAMERA_DEPS "" CACHE PATH "Pinned Windows camera dependency directory")
  if(PRESSENSE_CAMERA_DEPS)
    add_executable(pressense-camera src/windows_camera_worker.cpp src/human_detector.cpp)
    target_link_libraries(pressense-camera PRIVATE presence mf mfplat mfreadwrite mfuuid ole32 bcrypt)
    target_compile_definitions(pressense-camera PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
    target_include_directories(pressense-camera SYSTEM PRIVATE "${PRESSENSE_CAMERA_DEPS}/ort/build/native/include")
    strict_warnings(pressense-camera)
    set(camera_runtime "${PRESSENSE_CAMERA_DEPS}/ort/runtimes/win-x64/native")
    get_property(camera_multi_config GLOBAL PROPERTY GENERATOR_IS_MULTI_CONFIG)
    if(camera_multi_config)
      set(camera_output "${CMAKE_CURRENT_BINARY_DIR}/$<CONFIG>/camera")
    else()
      set(camera_output "${CMAKE_CURRENT_BINARY_DIR}/camera")
    endif()
    set_target_properties(pressense-camera PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${camera_output}")
    set(camera_assets
      "${PRESSENSE_CAMERA_DEPS}/person.onnx"
      "${PRESSENSE_CAMERA_DEPS}/License-person.txt"
      "${PRESSENSE_CAMERA_DEPS}/License-onnxruntime.txt"
      "${PRESSENSE_CAMERA_DEPS}/ThirdPartyNotices-onnxruntime.txt"
      "${camera_runtime}/onnxruntime.dll"
      "${camera_runtime}/onnxruntime_providers_shared.dll")
    add_custom_target(pressense_camera_assets ALL
      COMMAND ${CMAKE_COMMAND} -E make_directory "${camera_output}"
      COMMAND ${CMAKE_COMMAND} -E copy_if_different ${camera_assets} "${camera_output}"
      VERBATIM)
    add_dependencies(pressense pressense-camera pressense_camera_assets)
    install(TARGETS pressense-camera RUNTIME DESTINATION bin/camera)
    install(FILES ${camera_assets} DESTINATION bin/camera)
  endif()
elseif(APPLE)
  enable_language(OBJCXX)
  set_target_properties(pressense PROPERTIES OBJCXX_STANDARD 20 OBJCXX_STANDARD_REQUIRED YES)
  target_sources(pressense PRIVATE src/mac.mm src/camera_mac.mm)
  target_compile_options(pressense PRIVATE $<$<COMPILE_LANGUAGE:OBJCXX>:-fobjc-arc>)
  find_library(APPKIT AppKit REQUIRED)
  find_library(COREGRAPHICS CoreGraphics REQUIRED)
  find_library(COLORSYNC ColorSync REQUIRED)
  find_library(IOKIT IOKit REQUIRED)
  foreach(framework AVFoundation CoreMedia CoreVideo Vision)
    find_library(${framework}_LIB ${framework} REQUIRED)
    target_link_libraries(pressense PRIVATE ${${framework}_LIB})
  endforeach()
  target_link_options(pressense PRIVATE "LINKER:-sectcreate,__TEXT,__info_plist,${CMAKE_CURRENT_SOURCE_DIR}/src/CameraUsage.plist")
  set_property(TARGET pressense APPEND PROPERTY LINK_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/src/CameraUsage.plist")
  target_link_libraries(pressense PRIVATE ${APPKIT} ${COREGRAPHICS} ${COLORSYNC} ${IOKIT})
elseif(CMAKE_SYSTEM_NAME STREQUAL "Linux")
  enable_language(C)
  find_package(PkgConfig REQUIRED)
  pkg_check_modules(LINUX_KDE REQUIRED IMPORTED_TARGET wayland-client libsystemd libudev)
  find_program(WAYLAND_SCANNER wayland-scanner REQUIRED)
  find_file(KDE_DPMS_XML dpms.xml PATHS /usr/share/plasma-wayland-protocols
    ${CMAKE_SYSROOT}/usr/share/plasma-wayland-protocols REQUIRED)
  set(KDE_GENERATED "${CMAKE_CURRENT_BINARY_DIR}/wayland-kde")
  file(MAKE_DIRECTORY "${KDE_GENERATED}")
  add_custom_command(
    OUTPUT "${KDE_GENERATED}/kde-dpms.h" "${KDE_GENERATED}/kde-dpms.c"
    COMMAND "${WAYLAND_SCANNER}" client-header "${KDE_DPMS_XML}" "${KDE_GENERATED}/kde-dpms.h"
    COMMAND "${WAYLAND_SCANNER}" private-code "${KDE_DPMS_XML}" "${KDE_GENERATED}/kde-dpms.c"
    DEPENDS "${KDE_DPMS_XML}" VERBATIM)
  target_sources(pressense PRIVATE src/linux.cpp src/linux_camera.cpp src/linux_camera_child.cpp
    src/linux_session.cpp src/linux_dpms.cpp src/linux_serial.cpp
    "${KDE_GENERATED}/kde-dpms.h" "${KDE_GENERATED}/kde-dpms.c")
  target_include_directories(pressense PRIVATE "${KDE_GENERATED}")
  target_link_libraries(pressense PRIVATE PkgConfig::LINUX_KDE)
  set(PRESSENSE_CAMERA_DEPS "" CACHE PATH "Pinned Linux camera dependency directory")
  if(PRESSENSE_CAMERA_DEPS)
    find_package(OpenSSL 3 REQUIRED COMPONENTS Crypto)
    add_executable(pressense-camera src/linux_camera_worker.cpp src/linux_v4l2.cpp src/human_detector.cpp)
    target_link_libraries(pressense-camera PRIVATE presence PkgConfig::LINUX_KDE OpenSSL::Crypto ${CMAKE_DL_LIBS})
    target_include_directories(pressense-camera SYSTEM PRIVATE "${PRESSENSE_CAMERA_DEPS}/ort/include")
    strict_warnings(pressense-camera)
    set(camera_output "${CMAKE_CURRENT_BINARY_DIR}/camera")
    set_target_properties(pressense-camera PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${camera_output}")
    set(camera_assets
      "${PRESSENSE_CAMERA_DEPS}/person.onnx"
      "${PRESSENSE_CAMERA_DEPS}/License-person.txt"
      "${PRESSENSE_CAMERA_DEPS}/License-onnxruntime.txt"
      "${PRESSENSE_CAMERA_DEPS}/ThirdPartyNotices-onnxruntime.txt"
      "${PRESSENSE_CAMERA_DEPS}/ort/libonnxruntime.so"
      "${PRESSENSE_CAMERA_DEPS}/ort/libonnxruntime_providers_shared.so")
    add_custom_target(pressense_camera_assets ALL
      COMMAND ${CMAKE_COMMAND} -E make_directory "${camera_output}"
      COMMAND ${CMAKE_COMMAND} -E copy_if_different ${camera_assets} "${camera_output}"
      VERBATIM)
    add_dependencies(pressense pressense-camera pressense_camera_assets)
    install(TARGETS pressense-camera RUNTIME DESTINATION bin/camera)
    install(FILES ${camera_assets} DESTINATION bin/camera)
  endif()
endif()
install(TARGETS pressense RUNTIME DESTINATION bin)

include(CTest)
if(BUILD_TESTING)
  add_executable(pressense_tests tests/unit.cpp)
  target_link_libraries(pressense_tests PRIVATE presence)
  strict_warnings(pressense_tests)
  add_test(NAME engine COMMAND pressense_tests)
  add_executable(pressense_action_tests tests/actions.cpp)
  target_link_libraries(pressense_action_tests PRIVATE presence)
  strict_warnings(pressense_action_tests)
  add_test(NAME presence-actions COMMAND pressense_action_tests)
  add_executable(pressense_display_tests tests/displays.cpp)
  target_link_libraries(pressense_display_tests PRIVATE presence)
  strict_warnings(pressense_display_tests)
  add_test(NAME display-groups COMMAND pressense_display_tests ${CMAKE_CURRENT_SOURCE_DIR}/tests/fixtures)
  add_executable(pressense_desktop_pipe_fixture tests/desktop_pipe.cpp)
  target_link_libraries(pressense_desktop_pipe_fixture PRIVATE presence Threads::Threads)
  strict_warnings(pressense_desktop_pipe_fixture)
  if(UNIX)
    add_executable(pressense_posix_tests tests/posix.cpp)
    target_link_libraries(pressense_posix_tests PRIVATE presence)
    strict_warnings(pressense_posix_tests)
    add_test(NAME serial-emulator COMMAND pressense_posix_tests)
  endif()
  if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    add_executable(pressense_linux_camera_process_tests tests/linux_camera_process.cpp src/linux_camera_child.cpp)
    target_link_libraries(pressense_linux_camera_process_tests PRIVATE presence)
    strict_warnings(pressense_linux_camera_process_tests)
    add_test(NAME linux-camera-process COMMAND pressense_linux_camera_process_tests)
    set_tests_properties(linux-camera-process PROPERTIES TIMEOUT 6)
    if(TARGET pressense-camera)
      add_test(NAME linux-camera-inference COMMAND pressense camera-self-test)
      set_tests_properties(linux-camera-inference PROPERTIES TIMEOUT 12)
    endif()
    pkg_check_modules(KDE_TEST_SERVER REQUIRED IMPORTED_TARGET wayland-server)
    add_custom_command(OUTPUT "${KDE_GENERATED}/kde-dpms-server.h"
      COMMAND "${WAYLAND_SCANNER}" server-header "${KDE_DPMS_XML}" "${KDE_GENERATED}/kde-dpms-server.h"
      DEPENDS "${KDE_DPMS_XML}" VERBATIM)
    add_executable(pressense_kde_wire_tests tests/kde_wire.cpp src/linux_dpms.cpp
      "${KDE_GENERATED}/kde-dpms.h" "${KDE_GENERATED}/kde-dpms.c" "${KDE_GENERATED}/kde-dpms-server.h")
    target_include_directories(pressense_kde_wire_tests PRIVATE "${KDE_GENERATED}")
    target_link_libraries(pressense_kde_wire_tests PRIVATE presence Threads::Threads PkgConfig::LINUX_KDE PkgConfig::KDE_TEST_SERVER)
    strict_warnings(pressense_kde_wire_tests)
    add_test(NAME kde-dpms-state COMMAND pressense_kde_wire_tests --state)
    add_test(NAME kde-wayland-wire COMMAND pressense_kde_wire_tests)
    set_tests_properties(kde-wayland-wire PROPERTIES TIMEOUT 10 SKIP_RETURN_CODE 77)
  endif()
  add_test(NAME replay COMMAND ${CMAKE_COMMAND}
    -DAPP=$<TARGET_FILE:pressense> -DFIXTURES=${CMAKE_CURRENT_SOURCE_DIR}/tests/fixtures
    -P ${CMAKE_CURRENT_SOURCE_DIR}/tests/replay.cmake)
endif()
