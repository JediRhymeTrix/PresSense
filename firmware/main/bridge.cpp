#include "radar.hpp"
#include "sdkconfig.h"

#include "driver/uart.h"
#include "driver/usb_serial_jtag.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

#include <array>
#include <cstdint>

namespace {

using Bytes = std::span<const std::uint8_t>;
constexpr auto radar_port = UART_NUM_1;
constexpr char tag[] = "pressense";

bool ack(std::uint16_t expected) {
    constexpr std::uint32_t head = 0xfdfcfbfa;
    constexpr std::uint32_t tail = 0x04030201;
    constexpr auto timeout = pdMS_TO_TICKS(300);
    const auto start = xTaskGetTickCount();
    std::uint32_t recent = 0;
    std::array<std::uint8_t, 14> body{};
    std::size_t used = 0;
    std::size_t size = 0;
    bool reading = false;
    for (;;) {
        const auto elapsed = xTaskGetTickCount() - start;
        if (elapsed >= timeout) return false;
        std::uint8_t byte = 0;
        if (uart_read_bytes(radar_port, &byte, 1, timeout - elapsed) != 1) return false;
        recent = (recent << 8) | byte;
        if (!reading) {
            reading = recent == head;
            continue;
        }
        body[used++] = byte;
        if (used == 2) {
            size = static_cast<std::size_t>(body[0]) + 256 * body[1];
            if (size >= 4 && size <= 8) continue;
        } else if (used < size + 6) {
            continue;
        } else if (recent == tail && body[2] == (expected & 0xff) && body[3] == (expected >> 8)) {
            return body[4] == 0 && body[5] == 0;
        }
        used = 0;
        reading = recent == head;
    }
}

bool send(std::uint8_t command, Bytes parameters = {}) {
    std::array<std::uint8_t, 14> packet{0xfd, 0xfc, 0xfb, 0xfa, 0, 0, command, 0};
    packet[4] = static_cast<std::uint8_t>(2 + parameters.size());
    std::copy(parameters.begin(), parameters.end(), packet.begin() + 8);
    constexpr std::array<std::uint8_t, 4> tail{4, 3, 2, 1};
    std::copy(tail.begin(), tail.end(), packet.begin() + 8 + parameters.size());
    const auto length = 12 + parameters.size();
    return uart_write_bytes(radar_port, packet.data(), length) == static_cast<int>(length) &&
           ack(static_cast<std::uint16_t>(0x0100 | command));
}

void configure_uart() {
    static_assert(CONFIG_PRESSENSE_RX != CONFIG_PRESSENSE_TX);
    constexpr auto safe_radar_pin = [](int gpio) {
#if CONFIG_IDF_TARGET_ESP32S3
        // Exposed S3 header GPIO only. GPIO3 is a strap; USB uses 19 and 20.
        return gpio >= 1 && gpio <= 13 && gpio != 3;
#elif CONFIG_IDF_TARGET_ESP32C3
        // Preserve UART routing outside the boot, USB and SPI flash pins.
        return gpio >= 0 && gpio <= 21 && gpio != 2 && gpio != 8 && gpio != 9 &&
               (gpio < 11 || gpio > 19);
#else
#error Unsupported PresSense bridge target
#endif
    };
    static_assert(safe_radar_pin(CONFIG_PRESSENSE_RX) && safe_radar_pin(CONFIG_PRESSENSE_TX),
                  "Radar UART must avoid USB, flash and boot strapping pins");
    uart_config_t uart{};
    uart.baud_rate = 256000;
    uart.data_bits = UART_DATA_8_BITS;
    uart.parity = UART_PARITY_DISABLE;
    uart.stop_bits = UART_STOP_BITS_1;
    uart.flow_ctrl = UART_HW_FLOWCTRL_DISABLE;
    uart.source_clk = UART_SCLK_DEFAULT;
    ESP_ERROR_CHECK(uart_param_config(radar_port, &uart));
    ESP_ERROR_CHECK(uart_set_pin(radar_port, CONFIG_PRESSENSE_TX, CONFIG_PRESSENSE_RX,
                                UART_PIN_NO_CHANGE, UART_PIN_NO_CHANGE));
    ESP_ERROR_CHECK(uart_driver_install(radar_port, 512, 0, 0, nullptr, 0));
}

} // namespace

extern "C" void app_main() {
    configure_uart();
    // Let the radar finish booting if powered by the same connection.
    vTaskDelay(pdMS_TO_TICKS(750));
    constexpr std::array<std::uint8_t, 2> config_key{1, 0};
    if (!send(0xff, config_key)) {
        ESP_LOGE(tag, "radar did not enter configuration mode");
        return;
    }
#ifdef CONFIG_PRESSENSE_DISABLE_RADAR_BLUETOOTH
    constexpr std::array<std::uint8_t, 2> off{0, 0};
    if (send(0xa4, off) && send(0xa3)) {
        ESP_LOGI(tag, "radar accepted the Bluetooth disable and restart commands");
    } else {
        ESP_LOGE(tag, "radar Bluetooth commissioning failed");
    }
#else
    const auto engineering = send(0x62);
    const auto ended = send(0xfe);
    if (!engineering || !ended) {
        ESP_LOGE(tag, "radar engineering mode unavailable");
        return;
    }

    usb_serial_jtag_driver_config_t usb{};
    usb.tx_buffer_size = 256;
    usb.rx_buffer_size = 256;
    ESP_ERROR_CHECK(usb_serial_jtag_driver_install(&usb));
    pressense::RadarParser parser;
    std::array<std::uint8_t, 128> input{};
    for (;;) {
        if (uart_read_bytes(radar_port, input.data(), 1, portMAX_DELAY) != 1) {
            parser.reset();
            continue;
        }
        std::size_t queued = 0;
        int extra = 0;
        if (uart_get_buffered_data_len(radar_port, &queued) == ESP_OK && queued != 0) {
            extra = uart_read_bytes(radar_port, input.data() + 1, std::min(queued, input.size() - 1), 0);
        }
        const auto bytes = Bytes(input.data(), 1 + std::max(extra, 0));
        for (const auto byte : bytes) {
            if (const auto report = parser.push(byte); report && usb_serial_jtag_is_connected()) {
                usb_serial_jtag_write_bytes(report->wire.data(), report->wire.size(), pdMS_TO_TICKS(10));
            }
        }
    }
#endif
}
