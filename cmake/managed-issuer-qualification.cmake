include(cmake/independent-managed-issuer-witness.cmake)

# Only the source-reviewed production link may set this CMake target property.
# It is deliberately not a cache option or a claim of authority.
if(WIN32 AND BUILD_TESTING AND TARGET pressense-launcher)
  get_target_property(linked_provider pressense-launcher PRESSENSE_MANAGED_GENUINE_PROVIDER)
  if(linked_provider AND DEFINED PRESSENSE_MANAGED_PROOF_ROOT)
    find_package(Python3 REQUIRED COMPONENTS Interpreter)
    foreach(binding IN ITEMS COMMIT TREE RUN_ID WITNESS_SHA256 ISSUER_SHA256 VERIFIER_SHA256 ISSUER_POLICY_SHA256)
      if(NOT DEFINED PRESSENSE_MANAGED_PROOF_${binding} OR
         "${PRESSENSE_MANAGED_PROOF_${binding}}" STREQUAL "")
        message(FATAL_ERROR "Missing managed issuer qualification binding: ${binding}")
      endif()
    endforeach()
    if(NOT IS_ABSOLUTE "${PRESSENSE_MANAGED_PROOF_ROOT}")
      message(FATAL_ERROR "Managed issuer qualification requires a dedicated absolute work root")
    endif()
    set(root "${PRESSENSE_MANAGED_PROOF_ROOT}")
    add_test(NAME managed_windows_genuine_issuer_qualification CONFIGURATIONS Release
      COMMAND "${CMAKE_COMMAND}"
      "-DPYTHON=${Python3_EXECUTABLE}"
      "-DQUALIFY=${PROJECT_SOURCE_DIR}/.github/scripts/qualify-managed-windows-provider.py"
      "-DLAUNCHER=$<TARGET_FILE:pressense-launcher>"
      "-DROOT=${root}"
      "-DCOMMIT=${PRESSENSE_MANAGED_PROOF_COMMIT}"
      "-DTREE=${PRESSENSE_MANAGED_PROOF_TREE}"
      "-DRUN_ID=${PRESSENSE_MANAGED_PROOF_RUN_ID}"
      "-DWITNESS_SHA256=${PRESSENSE_MANAGED_PROOF_WITNESS_SHA256}"
      "-DISSUER_SHA256=${PRESSENSE_MANAGED_PROOF_ISSUER_SHA256}"
      "-DVERIFIER_SHA256=${PRESSENSE_MANAGED_PROOF_VERIFIER_SHA256}"
      "-DISSUER_POLICY_SHA256=${PRESSENSE_MANAGED_PROOF_ISSUER_POLICY_SHA256}"
      -P "${CMAKE_CURRENT_LIST_DIR}/capture-managed-issuer-qualification.cmake")
    set_tests_properties(managed_windows_genuine_issuer_qualification PROPERTIES TIMEOUT 60 RUN_SERIAL TRUE LABELS "prepublication-disposable;managed-issuer")
  endif()
endif()
