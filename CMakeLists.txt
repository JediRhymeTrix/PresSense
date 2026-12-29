cmake_minimum_required(VERSION 3.25)

# These qualification modes belong to the separate private source closure.
# Refuse stale cache or command-line requests before probing a compiler.
foreach(excluded_option IN ITEMS
    PRESSENSE_TEST_WINDOWS_MANAGED_BOOTSTRAP
    PRESSENSE_TEST_WINDOWS_LAUNCHER_DISPATCH
    PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS
    PRESSENSE_BUILD_PRIVATE_ROLE6_LOGICAL_TERMINAL)
  if(${excluded_option})
    message(FATAL_ERROR "${excluded_option} is not available in this source split; the private qualification sources are excluded.")
  endif()
endforeach()
unset(excluded_option)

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
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS desktop/Cargo.toml)
file(STRINGS desktop/Cargo.toml desktop_version REGEX "^version = " LIMIT_COUNT 1)
string(REGEX MATCH "[0-9]+[.][0-9]+[.][0-9]+[-.a-z0-9]*" app_version "${desktop_version}")
if(NOT app_version)
  message(FATAL_ERROR "Missing desktop release version")
endif()
target_compile_definitions(pressense PRIVATE PRESSENSE_VERSION="${app_version}")
target_link_libraries(pressense PRIVATE presence Threads::Threads)
strict_warnings(pressense)
if(WIN32)
  target_sources(pressense PRIVATE src/windows.cpp src/windows_exact_serial.cpp src/windows_exact_health.cpp src/windows_exact_tune.cpp src/camera_windows.cpp src/media_pause_windows.cpp)
  target_compile_definitions(pressense PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense PRIVATE user32 gdi32 wtsapi32 dxva2 shell32 advapi32 wintrust crypt32 windowsapp cfgmgr32)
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
    src/linux_session.cpp src/linux_dpms.cpp src/linux_serial.cpp src/media_pause_linux.cpp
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
  if(WIN32)
    add_executable(manual_camera_fixture tests/windows_manual_camera.cpp src/camera_windows.cpp)
    target_compile_definitions(manual_camera_fixture PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
    target_link_libraries(manual_camera_fixture PRIVATE presence shell32)
    strict_warnings(manual_camera_fixture)
    set_target_properties(manual_camera_fixture PROPERTIES RUNTIME_OUTPUT_DIRECTORY "mock-camera")
    add_custom_command(TARGET manual_camera_fixture POST_BUILD
      COMMAND ${CMAKE_COMMAND} -E make_directory "$<TARGET_FILE_DIR:manual_camera_fixture>/camera"
      COMMAND ${CMAKE_COMMAND} -E copy "$<TARGET_FILE:manual_camera_fixture>" "$<TARGET_FILE_DIR:manual_camera_fixture>/camera/pressense-camera.exe")
    add_test(NAME manual-camera-timing COMMAND manual_camera_fixture)
    set_tests_properties(manual-camera-timing PROPERTIES TIMEOUT 25)
  endif()
  add_executable(pressense_monitor_input_tests tests/monitor_input.cpp)
  target_include_directories(pressense_monitor_input_tests PRIVATE src)
  strict_warnings(pressense_monitor_input_tests)
  add_test(NAME monitor-input COMMAND pressense_monitor_input_tests)
  add_executable(pressense_tests tests/unit.cpp)
  target_link_libraries(pressense_tests PRIVATE presence)
  strict_warnings(pressense_tests)
  add_test(NAME engine COMMAND pressense_tests)
  add_executable(pressense_bridge_recovery_tests tests/bridge_recovery.cpp)
  target_include_directories(pressense_bridge_recovery_tests PRIVATE src)
  strict_warnings(pressense_bridge_recovery_tests)
  add_test(NAME bridge-recovery COMMAND pressense_bridge_recovery_tests)
  add_executable(pressense_developer_event_tests tests/developer_events.cpp)
  target_include_directories(pressense_developer_event_tests PRIVATE src)
  target_link_libraries(pressense_developer_event_tests PRIVATE presence Threads::Threads)
  strict_warnings(pressense_developer_event_tests)
  add_test(NAME developer-events COMMAND pressense_developer_event_tests)
  add_executable(pressense_action_tests tests/actions.cpp)
  target_link_libraries(pressense_action_tests PRIVATE presence)
  strict_warnings(pressense_action_tests)
  add_test(NAME presence-actions COMMAND pressense_action_tests)
  add_executable(pressense_display_tests tests/displays.cpp)
  target_link_libraries(pressense_display_tests PRIVATE presence Threads::Threads)
  strict_warnings(pressense_display_tests)
  add_executable(pressense_camera_exposure_tests tests/camera_exposure.cpp)
  target_include_directories(pressense_camera_exposure_tests PRIVATE src)
  add_test(NAME camera-exposure COMMAND pressense_camera_exposure_tests)
  add_test(NAME display-groups COMMAND pressense_display_tests ${CMAKE_CURRENT_SOURCE_DIR}/tests/fixtures)
  set(media_resume_fixtures receipt)
  # The stop-token signal belongs to the Windows resume worker. Keep its
  # portable regression on Linux, but do not require it from Apple libc++.
  if(WIN32 OR CMAKE_SYSTEM_NAME STREQUAL "Linux")
    list(APPEND media_resume_fixtures signal)
  endif()
  foreach(resume_fixture IN LISTS media_resume_fixtures)
    add_executable(pressense_media_resume_${resume_fixture}_tests tests/media_resume_${resume_fixture}.cpp)
    target_compile_features(pressense_media_resume_${resume_fixture}_tests PRIVATE cxx_std_20)
    target_include_directories(pressense_media_resume_${resume_fixture}_tests PRIVATE src)
    target_link_libraries(pressense_media_resume_${resume_fixture}_tests PRIVATE Threads::Threads)
    strict_warnings(pressense_media_resume_${resume_fixture}_tests)
    add_test(NAME media-resume-${resume_fixture} COMMAND pressense_media_resume_${resume_fixture}_tests)
  endforeach()
  if(WIN32)
    add_executable(pressense_media_resume_windows_tests tests/media_resume_windows_receipt.cpp)
    target_compile_features(pressense_media_resume_windows_tests PRIVATE cxx_std_20)
    target_compile_definitions(pressense_media_resume_windows_tests PRIVATE NOMINMAX _WIN32_WINNT=0x0A00)
    target_include_directories(pressense_media_resume_windows_tests PRIVATE src)
    target_link_libraries(pressense_media_resume_windows_tests PRIVATE Threads::Threads windowsapp)
    strict_warnings(pressense_media_resume_windows_tests)
    add_test(NAME media-resume-windows-fence COMMAND pressense_media_resume_windows_tests)
  endif()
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
      src/media_pause_linux.cpp src/linux_session.cpp
      "${KDE_GENERATED}/kde-dpms.h" "${KDE_GENERATED}/kde-dpms.c" "${KDE_GENERATED}/kde-dpms-server.h")
    target_include_directories(pressense_kde_wire_tests PRIVATE "${KDE_GENERATED}")
    target_link_libraries(pressense_kde_wire_tests PRIVATE presence Threads::Threads PkgConfig::LINUX_KDE PkgConfig::KDE_TEST_SERVER)
    strict_warnings(pressense_kde_wire_tests)
    add_test(NAME kde-dpms-state COMMAND pressense_kde_wire_tests --state)
    add_test(NAME kde-wayland-wire COMMAND pressense_kde_wire_tests)
    set_tests_properties(kde-wayland-wire PROPERTIES TIMEOUT 10 SKIP_RETURN_CODE 77)
  endif()
  add_executable(pressense_calibrated_presence_tests tests/calibrated_presence.cpp)
  target_include_directories(pressense_calibrated_presence_tests PRIVATE src)
  strict_warnings(pressense_calibrated_presence_tests)
  add_test(NAME calibrated-presence COMMAND pressense_calibrated_presence_tests)
  add_executable(pressense_calibrated_capture_proof_tests tests/calibrated_capture_proof.cpp)
  target_include_directories(pressense_calibrated_capture_proof_tests PRIVATE src)
  strict_warnings(pressense_calibrated_capture_proof_tests)
  add_test(NAME calibrated-capture-proof COMMAND pressense_calibrated_capture_proof_tests)
  add_test(NAME replay COMMAND ${CMAKE_COMMAND}
    -DAPP=$<TARGET_FILE:pressense> -DFIXTURES=${CMAKE_CURRENT_SOURCE_DIR}/tests/fixtures
    -P ${CMAKE_CURRENT_SOURCE_DIR}/tests/replay.cmake)
endif()

if(WIN32 AND BUILD_TESTING)
  add_executable(pressense_control_identity_tests tests/windows_control_identity.cpp)
  target_compile_features(pressense_control_identity_tests PRIVATE cxx_std_20)
  target_include_directories(pressense_control_identity_tests PRIVATE src)
  target_compile_definitions(pressense_control_identity_tests PRIVATE UNICODE _UNICODE _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense_control_identity_tests PRIVATE user32 wtsapi32 advapi32)
  add_test(NAME control-identity COMMAND pressense_control_identity_tests)

  add_executable(pressense_saver_close_tests tests/windows_saver_close_policy.cpp)
  target_compile_features(pressense_saver_close_tests PRIVATE cxx_std_20)
  target_include_directories(pressense_saver_close_tests PRIVATE src)
  target_compile_definitions(pressense_saver_close_tests PRIVATE UNICODE _UNICODE _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense_saver_close_tests PRIVATE user32 wtsapi32 advapi32 wintrust crypt32)
  if(MSVC)
    target_compile_options(pressense_saver_close_tests PRIVATE /W4 /WX)
  endif()
  add_test(NAME saver-close-policy COMMAND pressense_saver_close_tests)
endif()

# Isolated opt-in fixture; never build or ship it with the release by default.
option(PRESSENSE_TEST_WINDOWS_EXACT_SERIAL "Build the fake exact-interface transport fixture" OFF)
if(WIN32 AND PRESSENSE_TEST_WINDOWS_EXACT_SERIAL)
  enable_testing()
  add_executable(pressense_exact_serial_fixture tests/windows_exact_serial.cpp src/windows_exact_serial.cpp)
  target_include_directories(pressense_exact_serial_fixture PRIVATE src)
  target_compile_definitions(pressense_exact_serial_fixture PRIVATE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense_exact_serial_fixture PRIVATE cfgmgr32)
  strict_warnings(pressense_exact_serial_fixture)
  add_test(NAME pressense_exact_serial_fixture COMMAND pressense_exact_serial_fixture)
endif()

# Windows only, private manual qualification target. Not installed or shipped.
option(PRESSENSE_TEST_WINDOWS_MANAGED_BOOTSTRAP "Build the inert managed transaction fixture" OFF)
if(WIN32 AND PRESSENSE_TEST_WINDOWS_MANAGED_BOOTSTRAP)
  enable_testing()
  add_library(pressense_managed_bootstrap STATIC EXCLUDE_FROM_ALL
    desktop/src/update_bootstrap_windows.cpp
    desktop/src/update_transaction_windows.cpp
    desktop/src/update_terminal_windows.cpp
    desktop/src/update_desktop_bridge.cpp
    desktop/src/update_desktop_bridge_presend.cpp
    desktop/src/update_ready_windows.cpp
    desktop/src/update_enrollment_windows.cpp
    desktop/src/update_prior_owner_windows.cpp
    desktop/src/update_held_candidate_windows.cpp
    desktop/src/update_verifier_windows.cpp)
  target_compile_features(pressense_managed_bootstrap PUBLIC cxx_std_20)
  target_include_directories(pressense_managed_bootstrap PUBLIC desktop/src)
  target_compile_definitions(pressense_managed_bootstrap PRIVATE _WIN32_WINNT=0x0A00 PRESSENSE_PRESEND_INERT_FIXTURE)
  target_link_libraries(pressense_managed_bootstrap PUBLIC advapi32 bcrypt)
  strict_warnings(pressense_managed_bootstrap)
  add_executable(pressense_windows_bootstrap_fixture tests/windows_update_bootstrap.cpp)
  target_compile_definitions(pressense_windows_bootstrap_fixture PRIVATE _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense_windows_bootstrap_fixture PRIVATE pressense_managed_bootstrap)
  strict_warnings(pressense_windows_bootstrap_fixture)
  add_test(NAME windows-managed-bootstrap COMMAND
    powershell -NoProfile -NonInteractive
      -File "${CMAKE_CURRENT_SOURCE_DIR}/tests/run_windows_bootstrap_fixture.ps1"
      -Fixture "$<TARGET_FILE:pressense_windows_bootstrap_fixture>")
  add_executable(pressense_windows_reservation_fixture tests/windows_update_reservation.cpp)
  target_compile_definitions(pressense_windows_reservation_fixture PRIVATE _WIN32_WINNT=0x0A00 PRESSENSE_PRESEND_INERT_FIXTURE)
  target_link_libraries(pressense_windows_reservation_fixture PRIVATE pressense_managed_bootstrap)
  strict_warnings(pressense_windows_reservation_fixture)
  add_test(NAME windows-managed-presend COMMAND
    powershell -NoProfile -NonInteractive
      -File "${CMAKE_CURRENT_SOURCE_DIR}/tests/run_windows_reservation_fixture.ps1"
      -Fixture "$<TARGET_FILE:pressense_windows_reservation_fixture>")
endif()

# An executable smoke for launcher routing only; never packaged or installed.
option(PRESSENSE_TEST_WINDOWS_LAUNCHER_DISPATCH "Build the inert managed launcher dispatcher smoke" OFF)
if(WIN32 AND PRESSENSE_TEST_WINDOWS_LAUNCHER_DISPATCH)
  enable_testing()
  add_executable(pressense_windows_launcher_dispatch_fixture
    desktop/src/update_launcher_dispatch_windows.cpp
    tests/windows_update_launcher_dispatch.cpp)
  target_compile_features(pressense_windows_launcher_dispatch_fixture PRIVATE cxx_std_20)
  target_compile_definitions(pressense_windows_launcher_dispatch_fixture PRIVATE NOMINMAX _WIN32_WINNT=0x0A00)
  strict_warnings(pressense_windows_launcher_dispatch_fixture)
  foreach(role enroll active recovery late disposable-legacy-denied)
    add_test(NAME windows-managed-dispatch-${role} COMMAND pressense_windows_launcher_dispatch_fixture ${role})
  endforeach()
endif()

# Separate executable, not a normal host artifact. This target cannot enroll
# until a protected issuer and its native provider are provisioned.
option(PRESSENSE_BUILD_MANAGED_LAUNCHER "Build the unprovisioned managed Windows launcher" OFF)
option(PRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST "Require independently reviewed native issuer pins for the managed launcher" OFF)
if(PRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST AND NOT PRESSENSE_BUILD_MANAGED_LAUNCHER)
  message(FATAL_ERROR "Required native issuer pins must be bound to the managed Windows launcher")
endif()
option(PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS "Build the measured Launcher with only private role6 readiness intake" OFF)
if(PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS AND (NOT WIN32 OR NOT MSVC OR NOT PRESSENSE_BUILD_MANAGED_LAUNCHER))
  message(FATAL_ERROR "Private role6 readiness requires the isolated managed Windows Launcher")
endif()
option(PRESSENSE_BUILD_PRIVATE_ROLE6_LOGICAL_TERMINAL "Build the separately measured, non-effectful role6 logical Launcher" OFF)
if(PRESSENSE_BUILD_PRIVATE_ROLE6_LOGICAL_TERMINAL AND
    (NOT WIN32 OR NOT MSVC OR NOT PRESSENSE_BUILD_MANAGED_LAUNCHER OR PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS))
  message(FATAL_ERROR "Private role6 logical Launcher requires an independent variant of the isolated Launcher")
endif()
if(WIN32 AND PRESSENSE_BUILD_MANAGED_LAUNCHER)
  if(NOT EXISTS "${CMAKE_CURRENT_LIST_DIR}/cmake/managed-native-issuer-pins.cmake")
    message(FATAL_ERROR "Managed Windows launcher needs the separately reviewed native issuer source closure")
  endif()
  add_executable(pressense-launcher WIN32
    desktop/src/update_launcher_main_windows.cpp
    desktop/src/update_launcher_ingress_windows.cpp
    desktop/src/update_normal_enable_receipt_windows.cpp
    desktop/src/update_runtime_broker_wake_windows.cpp
    desktop/src/update_runtime_broker_projection_windows.cpp
    desktop/src/update_active_broker_windows.cpp
    desktop/src/update_committed_launcher_bootstrap_windows.cpp
    desktop/src/update_committed_launcher_unprovisioned_windows.cpp
    desktop/src/update_launcher_dispatch_windows.cpp
    desktop/src/update_launcher_protected_windows.cpp
    desktop/src/update_committed_session_custody_windows.cpp
    desktop/src/update_first_host_windows.cpp
    desktop/src/update_first_custody_pipe_windows.cpp
    desktop/src/update_first_regular_supervisor_windows.cpp
    desktop/src/update_supervised_stock_first_windows.cpp
    desktop/src/update_first_supplier_windows.cpp
    desktop/src/update_first_supplier_unprovisioned_windows.cpp
    desktop/src/update_stock_first_parent_windows.cpp
    desktop/src/update_measured_first_ingress_windows.cpp
    desktop/src/update_measured_disposable_pins_windows.cpp
    desktop/src/update_disposable_issuer_peer_windows.cpp
    desktop/src/update_disposable_launcher_entry_windows.cpp
    desktop/src/update_disposable_capsule_reader_windows.cpp
    desktop/src/update_disposable_broker_windows.cpp
    desktop/src/update_park_disposable_launcher_windows.cpp
    desktop/src/update_disposable_pipe_windows.cpp
    desktop/src/update_disposable_startup_transport_windows.cpp
    desktop/src/update_disposable_supplier_windows.cpp
    desktop/src/update_disposable_native_owner_windows.cpp
    desktop/src/update_disposable_candidate_windows.cpp
    desktop/src/update_disposable_supplier_unprovisioned_windows.cpp
    desktop/src/update_disposable_writer_windows.cpp
    desktop/src/update_exact_alpha_reader_windows.cpp
    desktop/src/update_canonical_alpha_decoder_windows.cpp
    desktop/src/update_pinned_initial_issuer_windows.cpp
    desktop/src/update_initial_issuer_windows.cpp
    desktop/src/update_bootstrap_windows.cpp
    desktop/src/update_enrollment_windows.cpp
    desktop/src/update_held_candidate_windows.cpp
    desktop/src/update_prior_owner_windows.cpp
    desktop/src/update_transaction_windows.cpp
    desktop/src/update_ready_windows.cpp
    desktop/src/update_terminal_windows.cpp
    desktop/src/update_verifier_windows.cpp)
  target_compile_features(pressense-launcher PRIVATE cxx_std_20)
  target_compile_definitions(pressense-launcher PRIVATE NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00)
  include(cmake/managed-native-issuer-pins.cmake)
  pressense_apply_managed_native_pin_manifest(pressense-launcher)
  if(PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS)
    foreach(pin PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256 PRESSENSE_PRIVATE_ROLE6_READY_COLLECTOR_SHA256)
      string(LENGTH "${${pin}}" width)
      if(NOT width EQUAL 64 OR NOT "${${pin}}" MATCHES "^[0-9a-f]+$" OR "${${pin}}" MATCHES "^0+$")
        message(FATAL_ERROR "Private role6 readiness must have separately measured nonempty ${pin}")
      endif()
    endforeach()
    if(NOT "${PRESSENSE_PRIVATE_ROLE6_READY_STAGE}" MATCHES "^[A-Za-z]:/[A-Za-z0-9_-]+(/[A-Za-z0-9_-]+)*$")
      message(FATAL_ERROR "Private role6 readiness requires fixed isolated stage")
    endif()
    set_target_properties(pressense-launcher PROPERTIES EXCLUDE_FROM_ALL TRUE
      RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-role6-readiness/$<CONFIG>")
    target_sources(pressense-launcher PRIVATE
      desktop/src/update_role6_readiness_entry_windows.cpp
      desktop/src/update_role6_logical_terminal_windows.cpp
      desktop/src/update_role6_commissioned_issuer_windows.cpp
      desktop/src/update_role6_original_launcher_windows.cpp
      desktop/src/update_role6_original_observer_channel_windows.cpp
      desktop/src/update_role6_issuer_transaction_windows.cpp
      desktop/src/update_role6_issuer_desktop_spawn_windows.cpp
      desktop/src/update_role6_desktop_prestart_windows.cpp
      desktop/src/update_role6_issuer_pipe_windows.cpp
      desktop/src/update_role6_quiesced_owner_windows.cpp
      desktop/src/update_role6_witness_relay_windows.cpp
      desktop/src/update_disposable_candidate_observer_windows.cpp
      desktop/src/update_disposable_issuer_reverted_windows.cpp)
    target_compile_definitions(pressense-launcher PRIVATE PRESSENSE_PRIVATE_ROLE6_READINESS_ENTRY
      PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER
      PRESSENSE_PRIVATE_ROLE6_READY_STAGE=L"${PRESSENSE_PRIVATE_ROLE6_READY_STAGE}"
      PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256="${PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256}"
      PRESSENSE_PRIVATE_ROLE6_READY_COLLECTOR_SHA256="${PRESSENSE_PRIVATE_ROLE6_READY_COLLECTOR_SHA256}")
    target_compile_options(pressense-launcher PRIVATE /Gy)
    target_link_options(pressense-launcher PRIVATE /OPT:REF)
  endif()
  if(PRESSENSE_BUILD_PRIVATE_ROLE6_LOGICAL_TERMINAL)
    string(LENGTH "${PRESSENSE_PRIVATE_ROLE6_LOGICAL_ISSUER_SHA256}" width)
    if(NOT width EQUAL 64 OR NOT "${PRESSENSE_PRIVATE_ROLE6_LOGICAL_ISSUER_SHA256}" MATCHES "^[0-9a-f]+$"
        OR "${PRESSENSE_PRIVATE_ROLE6_LOGICAL_ISSUER_SHA256}" MATCHES "^0+$")
      message(FATAL_ERROR "Private logical Launcher must pin the independently built physical issuer")
    endif()
    set_target_properties(pressense-launcher PROPERTIES EXCLUDE_FROM_ALL TRUE
      RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-role6-logical-terminal/$<CONFIG>")
    target_sources(pressense-launcher PRIVATE desktop/src/update_role6_logical_terminal_windows.cpp)
    target_compile_definitions(pressense-launcher PRIVATE PRESSENSE_PRIVATE_ROLE6_LOGICAL_TERMINAL
      PRESSENSE_PRIVATE_ROLE6_LOGICAL_ISSUER_SHA256="${PRESSENSE_PRIVATE_ROLE6_LOGICAL_ISSUER_SHA256}")
    target_compile_options(pressense-launcher PRIVATE /Gy)
    target_link_options(pressense-launcher PRIVATE /OPT:REF)
  endif()
  target_link_libraries(pressense-launcher PRIVATE advapi32 bcrypt crypt32)
  strict_warnings(pressense-launcher)
endif()
option(PRESSENSE_BUILD_PRIVATE_STOCK_FIRST_ISSUER
  "Compile the isolated stock-FIRST issuer with no commissioning source" OFF)
if(PRESSENSE_BUILD_PRIVATE_STOCK_FIRST_ISSUER)
  if(NOT WIN32 OR NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8 OR NOT TARGET pressense-launcher)
    message(FATAL_ERROR "Private stock FIRST issuer requires managed MSVC x64 launcher sources")
  endif()
  if(PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS OR PRESSENSE_BUILD_PRIVATE_ROLE6_LOGICAL_TERMINAL)
    message(FATAL_ERROR "Private stock FIRST issuer cannot reuse a disposable launcher source mode")
  endif()
  get_target_property(PRESSENSE_STOCK_FIRST_COMPONENTS pressense-launcher SOURCES)
  list(REMOVE_ITEM PRESSENSE_STOCK_FIRST_COMPONENTS desktop/src/update_launcher_main_windows.cpp)
  add_executable(pressense-stock-first-issuer WIN32 EXCLUDE_FROM_ALL
    ${PRESSENSE_STOCK_FIRST_COMPONENTS}
    desktop/src/update_stock_first_issuer_entry_windows.cpp
    desktop/src/update_stock_first_origin_windows.cpp
    desktop/src/update_stock_first_origin_unprovisioned_windows.cpp
    desktop/src/update_stock_first_issuer_unprovisioned_windows.cpp)
  # This executable has no approved commissioning source and accepts no pin
  # overrides. Keep external trust policy completely outside this dry target.
  set_target_properties(pressense-stock-first-issuer PROPERTIES
    OUTPUT_NAME "pressense-launcher"
    RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-stock-first-issuer/$<CONFIG>")
  target_compile_features(pressense-stock-first-issuer PRIVATE cxx_std_20)
  target_compile_definitions(pressense-stock-first-issuer PRIVATE NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00
    PRESSENSE_PRIVATE_STOCK_ORIGIN)
  target_link_libraries(pressense-stock-first-issuer PRIVATE advapi32 bcrypt crypt32)
  strict_warnings(pressense-stock-first-issuer)
  add_executable(pressense-stock-role4-archive-check EXCLUDE_FROM_ALL
    tests/stock_role4_archive_windows.cpp desktop/src/update_canonical_alpha_decoder_windows.cpp)
  target_compile_features(pressense-stock-role4-archive-check PRIVATE cxx_std_20)
  target_compile_definitions(pressense-stock-role4-archive-check PRIVATE NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00)
  strict_warnings(pressense-stock-role4-archive-check)
endif()
option(PRESSENSE_BUILD_REVIEWED_STOCK_FIRST_ISSUER
  "Link the separately reviewed stock-FIRST stock provider and measured Role 4" OFF)
if(PRESSENSE_BUILD_REVIEWED_STOCK_FIRST_ISSUER)
  if(NOT WIN32 OR NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8 OR NOT TARGET pressense-launcher OR
     NOT CMAKE_CXX_COMPILER_ARCHITECTURE_ID STREQUAL "x64")
    message(FATAL_ERROR "Reviewed stock FIRST issuer requires managed MSVC x64 launcher sources")
  endif()
  if(PRESSENSE_BUILD_PRIVATE_STOCK_FIRST_ISSUER OR PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS OR
     PRESSENSE_BUILD_PRIVATE_ROLE6_LOGICAL_TERMINAL OR PRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST)
    message(FATAL_ERROR "Reviewed stock issuer prelink is independent of dry, disposable and four-role product links")
  endif()
  include(cmake/reviewed-stock-first-issuer.cmake)
  pressense_read_reviewed_stock_first_pin(stock_role4
    "${PRESSENSE_REVIEWED_STOCK_PRELINK}" "${PRESSENSE_REVIEWED_STOCK_PRELINK_SHA256}"
    "${PRESSENSE_REVIEWED_STOCK_SOURCE_COMMIT}" "${PRESSENSE_REVIEWED_STOCK_SOURCE_TREE}"
    "${PRESSENSE_REVIEWED_STOCK_PROVIDER_CPP}" "${PRESSENSE_REVIEWED_STOCK_ROLE4_EXE}")
  get_target_property(reviewed_stock_sources pressense-launcher SOURCES)
  list(REMOVE_ITEM reviewed_stock_sources desktop/src/update_launcher_main_windows.cpp)
  add_executable(pressense-reviewed-stock-first-issuer WIN32 EXCLUDE_FROM_ALL
    ${reviewed_stock_sources}
    desktop/src/update_stock_first_issuer_entry_windows.cpp
    desktop/src/update_stock_first_origin_windows.cpp
    desktop/src/update_stock_bootstrap_receipt_windows.cpp
    desktop/src/update_reviewed_stock_local_supply_windows.cpp
    "${PRESSENSE_REVIEWED_STOCK_PROVIDER_CPP}")
  # The private operator provider implements only the exact already-held
  # original supplier; built-in runtime consumes both halves once. Neither
  # unprovisioned TU is part of this target.
  # A link or its measurement does not provision that source or enroll stock.
  set_target_properties(pressense-reviewed-stock-first-issuer PROPERTIES
    OUTPUT_NAME "pressense-launcher"
    RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/reviewed-stock-first-issuer/$<CONFIG>")
  target_compile_features(pressense-reviewed-stock-first-issuer PRIVATE cxx_std_20)
  target_include_directories(pressense-reviewed-stock-first-issuer PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/desktop/src")
  target_compile_definitions(pressense-reviewed-stock-first-issuer PRIVATE NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00
    PRESSENSE_PRIVATE_STOCK_ORIGIN PRESSENSE_REVIEWED_STOCK_ISSUER_TARGET
    "$<$<CONFIG:Release>:PRESSENSE_STOCK_FIRST_VERIFIER_SHA256=\"${stock_role4}\">")
  target_link_libraries(pressense-reviewed-stock-first-issuer PRIVATE advapi32 bcrypt crypt32)
  strict_warnings(pressense-reviewed-stock-first-issuer)
endif()
option(PRESSENSE_BUILD_PRIVATE_STOCK_SUPERVISOR
  "Build the isolated medium FIRST supervisor (unprovisioned, never the Admin writer)" OFF)
if(PRESSENSE_BUILD_PRIVATE_STOCK_SUPERVISOR)
  if(NOT WIN32 OR NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8 OR NOT TARGET pressense-launcher)
    message(FATAL_ERROR "Private stock supervisor requires managed MSVC x64 launcher sources")
  endif()
  if(PRESSENSE_BUILD_PRIVATE_ROLE6_READINESS OR PRESSENSE_BUILD_PRIVATE_ROLE6_LOGICAL_TERMINAL)
    message(FATAL_ERROR "Private stock supervisor cannot reuse disposable launcher source modes")
  endif()
  get_target_property(private_stock_supervisor_sources pressense-launcher SOURCES)
  list(REMOVE_ITEM private_stock_supervisor_sources desktop/src/update_launcher_main_windows.cpp)
  add_executable(pressense-private-stock-supervisor WIN32 EXCLUDE_FROM_ALL
    ${private_stock_supervisor_sources}
    desktop/src/update_private_stock_supervisor_windows.cpp
    desktop/src/update_private_stock_supervisor_unprovisioned_windows.cpp
    desktop/src/update_stock_psi1_channel_windows.cpp)
  set_target_properties(pressense-private-stock-supervisor PROPERTIES
    OUTPUT_NAME "pressense-launcher"
    RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-stock-first-supervisor/$<CONFIG>")
  target_compile_features(pressense-private-stock-supervisor PRIVATE cxx_std_20)
  target_compile_definitions(pressense-private-stock-supervisor PRIVATE NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00
    PRESSENSE_PRIVATE_STOCK_SUPERVISOR)
  target_link_libraries(pressense-private-stock-supervisor PRIVATE advapi32 bcrypt crypt32)
  strict_warnings(pressense-private-stock-supervisor)
endif()
# Ordinary source distributions do not carry the private Windows qualification
# suite. Never quietly omit it from an explicitly requested qualification.
if(WIN32)
  set(private_windows_modules
    managed-issuer-qualification predecessor-commissioning-runner predecessor-launch-authority)
  set(private_windows_module_count 0)
  foreach(module IN LISTS private_windows_modules)
    if(EXISTS "${CMAKE_CURRENT_LIST_DIR}/cmake/${module}.cmake")
      math(EXPR private_windows_module_count "${private_windows_module_count} + 1")
    endif()
  endforeach()
  if(private_windows_module_count EQUAL 3)
    foreach(module IN LISTS private_windows_modules)
      include("${CMAKE_CURRENT_LIST_DIR}/cmake/${module}.cmake")
    endforeach()
  elseif(private_windows_module_count GREATER 0 OR
         DEFINED PRESSENSE_MANAGED_PROOF_ROOT OR PRESSENSE_BUILD_MANAGED_LAUNCHER OR
         PRESSENSE_BUILD_INDEPENDENT_MANAGED_WITNESS OR
         PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COMMISSIONING_RUNNER OR
         PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COLLECTOR_HOST OR
         PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_HOST OR
         PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE7 OR
         PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE6 OR
         PRESSENSE_BUILD_PRIVATE_PREDECESSOR_BOOTSTRAP_ISSUER OR
         PRESSENSE_BUILD_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY OR
         PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY OR
         PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_BRIDGE OR
         PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_FILES OR
         PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROLE7_OBSERVER_HOST)
    message(FATAL_ERROR "Windows qualification needs the complete separately reviewed source closure")
  endif()
endif()
