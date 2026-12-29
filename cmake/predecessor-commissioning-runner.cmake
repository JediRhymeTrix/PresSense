# Explicit build-only refusal executable; never install, package or register it.
option(PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COMMISSIONING_RUNNER
    "Build the isolated predecessor commissioning runner with approval provider absent" OFF)
if(WIN32 AND PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COMMISSIONING_RUNNER)
    add_executable(pressense-predecessor-commissioning-runner EXCLUDE_FROM_ALL
        desktop/src/update_predecessor_commissioning_runner_windows.cpp)
    # The protected four-role inventory names the measured Supervisor as
    # its Launcher role. Never emit this private binary in the ordinary
    # Launcher output or add it to installation/package rules.
    set_target_properties(pressense-predecessor-commissioning-runner PROPERTIES
        OUTPUT_NAME "pressense-launcher"
        RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-predecessor-runner/$<CONFIG>")
    target_compile_features(pressense-predecessor-commissioning-runner PRIVATE cxx_std_20)
    target_compile_definitions(pressense-predecessor-commissioning-runner PRIVATE
        PRESSENSE_PRIVATE_PREDECESSOR_COMMISSIONING_RUNNER NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00)
    target_link_libraries(pressense-predecessor-commissioning-runner PRIVATE advapi32)
    strict_warnings(pressense-predecessor-commissioning-runner)
endif()

# Separately linked, issuer-only, never installed or registered as a test.
# Pins identify already measured approved builds; a missing/zero/malformed
# or same-role pin is a configuration error, not an acceptance bypass.
option(PRESSENSE_BUILD_PRIVATE_PREDECESSOR_BOOTSTRAP_ISSUER
    "Build the isolated predecessor bootstrap issuer from independently approved pins" OFF)
if(WIN32 AND MSVC AND PRESSENSE_BUILD_PRIVATE_PREDECESSOR_BOOTSTRAP_ISSUER)
    foreach(pin PRESSENSE_PRIVATE_PREDECESSOR_SUPERVISOR_SHA256 PRESSENSE_PRIVATE_PREDECESSOR_VERIFIER_SHA256)
        string(LENGTH "${${pin}}" pin_length)
        if(NOT pin_length EQUAL 64 OR NOT "${${pin}}" MATCHES "^[0-9a-f]+$" OR "${${pin}}" MATCHES "^0+$")
            message(FATAL_ERROR "Unavailable or invalid independently approved private predecessor pin: ${pin}")
        endif()
    endforeach()
    if(PRESSENSE_PRIVATE_PREDECESSOR_SUPERVISOR_SHA256 STREQUAL PRESSENSE_PRIVATE_PREDECESSOR_VERIFIER_SHA256)
        message(FATAL_ERROR "Private predecessor Supervisor and verifier pins must be distinct")
    endif()
    add_executable(pressense-predecessor-bootstrap-issuer EXCLUDE_FROM_ALL
        desktop/src/update_predecessor_issuer_entry_windows.cpp
        desktop/src/update_predecessor_issuer_policy_receive_windows.cpp
        desktop/src/update_predecessor_issuer_policy_wire_windows.cpp
        desktop/src/update_predecessor_startup_provider_windows.cpp
        desktop/src/update_predecessor_setup_transport_windows.cpp
        desktop/src/update_predecessor_clean_runner_setup_windows.cpp
        desktop/src/update_predecessor_lease_windows.cpp
        desktop/src/update_disposable_writer_windows.cpp
        desktop/src/update_bootstrap_windows.cpp
        desktop/src/update_prior_owner_windows.cpp
        desktop/src/update_verifier_windows.cpp)
    set_target_properties(pressense-predecessor-bootstrap-issuer PROPERTIES
        OUTPUT_NAME pressense-launcher
        RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-predecessor-issuer")
    target_compile_features(pressense-predecessor-bootstrap-issuer PRIVATE cxx_std_20)
    target_compile_definitions(pressense-predecessor-bootstrap-issuer PRIVATE
        PRESSENSE_PREDECESSOR_ISSUER_ENTRY_BUILD PRESSENSE_COMMISSIONED_PREDECESSOR_ISSUER_STARTUP
        PRESSENSE_COMMISSIONED_PREDECESSOR_ISSUER_LOCAL_POLICY PRESSENSE_PREDECESSOR_SETUP_TRANSPORT_BUILD
        PRESSENSE_DISPOSABLE_PREDECESSOR_ONLY_BUILD NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00
        PRESSENSE_PREDECESSOR_RUNNER_SUPERVISOR_SHA256="${PRESSENSE_PRIVATE_PREDECESSOR_SUPERVISOR_SHA256}"
        PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256="${PRESSENSE_PRIVATE_PREDECESSOR_VERIFIER_SHA256}")
    target_link_options(pressense-predecessor-bootstrap-issuer PRIVATE /OPT:REF)
    target_link_libraries(pressense-predecessor-bootstrap-issuer PRIVATE advapi32 bcrypt crypt32)
    strict_warnings(pressense-predecessor-bootstrap-issuer)
endif()
