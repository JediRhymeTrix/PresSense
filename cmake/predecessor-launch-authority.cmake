# Private workstation qualification only. Never pack, install, dispatch or
# register as a test; the uncommissioned binary refuses before file IO.
option(PRESSENSE_BUILD_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY
    "Build isolated Windows predecessor launch-authority executable" OFF)
option(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY
    "Compile fixed independently approved private authority policy" OFF)
option(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_BRIDGE
    "Use paired private PRA2 role7 carrier, never a stock route" OFF)
option(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_FILES
    "Wire paired independent role7 immutable-file publication (no observer configured by this build)" OFF)
if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_FILES AND
    (NOT PRESSENSE_BUILD_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY OR
     NOT PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY OR
     NOT PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_BRIDGE))
    message(FATAL_ERROR "Private role7 file publication requires paired PRA2 authority configuration")
endif()
option(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROLE7_OBSERVER_HOST
    "Consume a separate measured protected role7 observer carrier (private authority only)" OFF)
if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROLE7_OBSERVER_HOST AND NOT PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_FILES)
    message(FATAL_ERROR "Private root role7 observer requires paired immutable-result publication")
endif()
if(WIN32 AND MSVC AND PRESSENSE_BUILD_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY)
    set(authority pressense-predecessor-launch-authority)
    add_executable(${authority} EXCLUDE_FROM_ALL
        desktop/src/update_predecessor_authority_local_plan_windows.cpp)
    set_target_properties(${authority} PROPERTIES OUTPUT_NAME pressense-launcher
        RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-predecessor-authority/$<CONFIG>")
    target_compile_features(${authority} PRIVATE cxx_std_20)
    target_compile_definitions(${authority} PRIVATE
        PRESSENSE_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY_ENTRY NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00)
    target_compile_options(${authority} PRIVATE /Gy)
    target_link_options(${authority} PRIVATE /OPT:REF)
    strict_warnings(${authority})
    if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY)
        foreach(pin PRESSENSE_PREDECESSOR_ROOT_SOURCE_SHA PRESSENSE_PREDECESSOR_ROOT_TREE_SHA PRESSENSE_PREDECESSOR_SETUP_VERIFIER_SHA256 PRESSENSE_PREDECESSOR_ROOT_COLLECTOR_SHA256)
            string(LENGTH "${${pin}}" width)
            set(expected 40)
            if(pin STREQUAL "PRESSENSE_PREDECESSOR_SETUP_VERIFIER_SHA256" OR pin STREQUAL "PRESSENSE_PREDECESSOR_ROOT_COLLECTOR_SHA256")
                set(expected 64)
            endif()
            if(NOT width EQUAL expected OR NOT "${${pin}}" MATCHES "^[0-9a-f]+$" OR "${${pin}}" MATCHES "^0+$")
                message(FATAL_ERROR "Private predecessor launch authority needs an independent valid ${pin}")
            endif()
        endforeach()
        foreach(env PRESSENSE_PREDECESSOR_ROOT_ROLE8_ENV_ID PRESSENSE_PREDECESSOR_ROOT_ROLE7_ENV_ID)
            string(LENGTH "${${env}}" width)
            if(width GREATER 18 OR NOT "${${env}}" MATCHES "^[1-9][0-9]*$")
                message(FATAL_ERROR "Private predecessor launch authority needs an independent valid ${env}")
            endif()
        endforeach()
        if(PRESSENSE_PREDECESSOR_ROOT_ROLE8_ENV_ID STREQUAL PRESSENSE_PREDECESSOR_ROOT_ROLE7_ENV_ID
            OR NOT "${PRESSENSE_PREDECESSOR_ROOT_STAGE}" MATCHES "^[A-Za-z]:/[A-Za-z0-9_-]+(/[A-Za-z0-9_-]+)*$")
            message(FATAL_ERROR "Private predecessor launch authority needs distinct environments and an exact fixed NTFS staging path")
        endif()
        target_sources(${authority} PRIVATE
            desktop/src/update_predecessor_launch_authority_windows.cpp
            desktop/src/update_predecessor_setup_verifier_windows.cpp
            desktop/src/update_predecessor_setup_transport_windows.cpp
            desktop/src/update_predecessor_approval_watch_windows.cpp
            desktop/src/update_exact_alpha_reader_windows.cpp
            desktop/src/update_verifier_windows.cpp
            desktop/src/update_bootstrap_windows.cpp)
        target_compile_definitions(${authority} PRIVATE
            PRESSENSE_PRIVATE_PREDECESSOR_LAUNCH_AUTHORITY_BUILD PRESSENSE_NATIVE_PREDECESSOR_SETUP_ROLE8
            PRESSENSE_PREDECESSOR_SETUP_TRANSPORT_BUILD
            PRESSENSE_PREDECESSOR_ROOT_STAGE=L"${PRESSENSE_PREDECESSOR_ROOT_STAGE}"
            PRESSENSE_PREDECESSOR_ROOT_SOURCE_SHA="${PRESSENSE_PREDECESSOR_ROOT_SOURCE_SHA}"
            PRESSENSE_PREDECESSOR_ROOT_TREE_SHA="${PRESSENSE_PREDECESSOR_ROOT_TREE_SHA}"
            PRESSENSE_PREDECESSOR_ROOT_COLLECTOR_SHA256="${PRESSENSE_PREDECESSOR_ROOT_COLLECTOR_SHA256}"
            PRESSENSE_PREDECESSOR_SETUP_VERIFIER_SHA256="${PRESSENSE_PREDECESSOR_SETUP_VERIFIER_SHA256}"
            PRESSENSE_PREDECESSOR_ROOT_ROLE8_ENV_ID=${PRESSENSE_PREDECESSOR_ROOT_ROLE8_ENV_ID}
            PRESSENSE_PREDECESSOR_ROOT_ROLE7_ENV_ID=${PRESSENSE_PREDECESSOR_ROOT_ROLE7_ENV_ID})
        target_link_libraries(${authority} PRIVATE advapi32 bcrypt crypt32)
        if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_BRIDGE)
            target_sources(${authority} PRIVATE
                desktop/src/update_predecessor_role7_alias_bridge_windows.cpp
                desktop/src/update_predecessor_role7_observer_pair_windows.cpp
                desktop/src/update_predecessor_observer_transport_windows.cpp)
            target_compile_definitions(${authority} PRIVATE
                PRESSENSE_PRIVATE_PREDECESSOR_ROLE7_ALIAS_BRIDGE PRESSENSE_PRIVATE_PREDECESSOR_ROLE7_OBSERVER_PAIR)
            if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROOT_ROLE7_FILES)
                target_sources(${authority} PRIVATE
                    desktop/src/update_predecessor_root_role7_publication_windows.cpp
                    desktop/src/update_predecessor_role7_result_ingress_windows.cpp)
                target_compile_definitions(${authority} PRIVATE
                    PRESSENSE_PRIVATE_PREDECESSOR_ROLE7_RESULT_INGRESS PRESSENSE_PRIVATE_PREDECESSOR_ROLE7_FILE_PUBLICATION)
                if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_ROLE7_OBSERVER_HOST)
                    target_sources(${authority} PRIVATE desktop/src/update_predecessor_root_role7_observer_windows.cpp)
                    target_compile_definitions(${authority} PRIVATE PRESSENSE_PRIVATE_PREDECESSOR_ROLE7_OBSERVER_HOST)
                endif()
            endif()
        endif()
    endif()
endif()

option(PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COLLECTOR_HOST
    "Build isolated Windows role8 collector host (refusal unless configured)" OFF)
option(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_HOST
    "Compile privately commissioned role8 collector inventory policy" OFF)
option(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE7
    "Use the measured host role7 rendezvous and matched authority carrier" OFF)
option(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE6
    "Build the same private measured Collector with the fixed read-only original role6 worker" OFF)
if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE6 AND
    (NOT PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_HOST OR
     NOT PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COLLECTOR_HOST))
    message(FATAL_ERROR "Private role6 relay requires a configured measured collector")
endif()
if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE7 AND
    (NOT PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_HOST OR
     NOT PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COLLECTOR_HOST))
    message(FATAL_ERROR "Private role7 relay requires a configured measured collector")
endif()
if(WIN32 AND MSVC AND PRESSENSE_BUILD_PRIVATE_PREDECESSOR_COLLECTOR_HOST)
    set(collector pressense-predecessor-role8-collector)
    add_executable(${collector} EXCLUDE_FROM_ALL desktop/src/update_predecessor_collector_entry_windows.cpp)
    set_target_properties(${collector} PROPERTIES
        RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/private-predecessor-collector/$<CONFIG>")
    target_compile_features(${collector} PRIVATE cxx_std_20)
    target_compile_definitions(${collector} PRIVATE NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00)
    target_compile_options(${collector} PRIVATE /Gy)
    target_link_options(${collector} PRIVATE /OPT:REF)
    strict_warnings(${collector})
    if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_HOST)
        string(LENGTH "${PRESSENSE_PREDECESSOR_COLLECTOR_RUNTIME_MANIFEST_SHA256}" width)
        if(NOT width EQUAL 64 OR NOT "${PRESSENSE_PREDECESSOR_COLLECTOR_RUNTIME_MANIFEST_SHA256}" MATCHES "^[0-9a-f]+$"
            OR "${PRESSENSE_PREDECESSOR_COLLECTOR_RUNTIME_MANIFEST_SHA256}" MATCHES "^0+$"
            OR NOT "${PRESSENSE_PREDECESSOR_ROOT_STAGE}" MATCHES "^[A-Za-z]:/[A-Za-z0-9_-]+(/[A-Za-z0-9_-]+)*$")
            message(FATAL_ERROR "Private role8 collector needs independent exact runtime manifest and fixed staging root")
        endif()
        target_sources(${collector} PRIVATE
            desktop/src/update_predecessor_collector_root_handoff_windows.cpp
            desktop/src/update_predecessor_setup_transport_windows.cpp
            desktop/src/update_bootstrap_windows.cpp
            desktop/src/update_verifier_windows.cpp)
        target_compile_definitions(${collector} PRIVATE PRESSENSE_PRIVATE_PREDECESSOR_COLLECTOR_HOST
            PRESSENSE_PREDECESSOR_SETUP_TRANSPORT_BUILD
            PRESSENSE_PREDECESSOR_ROOT_STAGE=L"${PRESSENSE_PREDECESSOR_ROOT_STAGE}"
            PRESSENSE_PREDECESSOR_COLLECTOR_RUNTIME_MANIFEST_SHA256=L"${PRESSENSE_PREDECESSOR_COLLECTOR_RUNTIME_MANIFEST_SHA256}")
        target_link_libraries(${collector} PRIVATE advapi32 bcrypt crypt32)
        if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE6)
            target_sources(${collector} PRIVATE desktop/src/update_role6_collector_relay_windows.cpp)
            target_compile_definitions(${collector} PRIVATE PRESSENSE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE6)
        endif()
        if(PRESSENSE_CONFIGURE_PRIVATE_PREDECESSOR_COLLECTOR_ROLE7)
            target_sources(${collector} PRIVATE
                desktop/src/update_predecessor_collector_role7_windows.cpp
                desktop/src/update_predecessor_root_role7_publication_windows.cpp
                desktop/src/update_predecessor_role7_result_ingress_windows.cpp)
            target_compile_definitions(${collector} PRIVATE
                PRESSENSE_PRIVATE_PREDECESSOR_ROLE7_OBSERVER_HOST PRESSENSE_PRIVATE_PREDECESSOR_ROLE7_RESULT_INGRESS)
        endif()
    endif()
endif()
