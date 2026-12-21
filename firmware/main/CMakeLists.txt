idf_component_register(SRCS "bridge.cpp" INCLUDE_DIRS "../../src"
                       REQUIRES esp_app_format esp_driver_uart esp_driver_usb_serial_jtag)
target_compile_features(${COMPONENT_LIB} PRIVATE cxx_std_20)
