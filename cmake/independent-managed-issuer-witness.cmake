# Only builds the unprovisioned independent witness reference. Installation
# and the genuine qualification registration still require separate approved
# kit custody and a genuinely linked protected provider on the launcher.
option(PRESSENSE_BUILD_INDEPENDENT_MANAGED_WITNESS "Build the unprovisioned native witness" OFF)
if(WIN32 AND PRESSENSE_BUILD_INDEPENDENT_MANAGED_WITNESS)
  add_executable(pressense-managed-issuer-witness
    desktop/src/managed_issuer_witness_windows.cpp
    desktop/src/managed_issuer_witness_unprovisioned_windows.cpp
    desktop/src/update_bootstrap_windows.cpp
    desktop/src/update_verifier_windows.cpp)
  target_compile_features(pressense-managed-issuer-witness PRIVATE cxx_std_20)
  target_compile_definitions(pressense-managed-issuer-witness PRIVATE NOMINMAX UNICODE _UNICODE _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense-managed-issuer-witness PRIVATE bcrypt advapi32)
  strict_warnings(pressense-managed-issuer-witness)
endif()
