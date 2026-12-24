#include "bridge_recovery.hpp"
#include "radar.hpp"
#include "sdkconfig.h"

#include "driver/uart.h"
#include "driver/usb_serial_jtag.h"
#include "esp_log.h"
#include "esp_app_desc.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "freertos/semphr.h"

#include <array>
#include <atomic>
#include <cstdio>
#include <cstdint>

namespace {

using Bytes = std::span<const std::uint8_t>;
constexpr auto radar_port = UART_NUM_1;
#ifdef CONFIG_PRESSENSE_DISABLE_RADAR_BLUETOOTH
constexpr char tag[] = "pressense";
#endif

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

#ifndef CONFIG_PRESSENSE_DISABLE_RADAR_BLUETOOTH
std::atomic<bool> radar_ready = false;
SemaphoreHandle_t usb_tx = nullptr;

void write_usb(const void* data, std::size_t length) {
    if (!usb_serial_jtag_is_connected() ||
        xSemaphoreTake(usb_tx, pdMS_TO_TICKS(15)) != pdTRUE) return;
    usb_serial_jtag_write_bytes(data, length, pdMS_TO_TICKS(10));
    xSemaphoreGive(usb_tx);
}

void health_replies(void*) {
    std::array<char, 14> request{};
    std::size_t used = 0;
    bool overflow = false;
    char byte = 0;
    for (;;) {
        if (usb_serial_jtag_read_bytes(&byte, 1, portMAX_DELAY) != 1) continue;
        if (byte != '\n') {
            if (used < request.size()) request[used++] = byte;
            else overflow = true;
            continue;
        }
        const auto hex = [](char ch) {
            return (ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'f');
        };
        if (!overflow && used == 13 && std::equal(request.begin(), request.begin() + 5, "PSH? ") &&
            std::all_of(request.begin() + 5, request.begin() + 13, hex)) {
            std::array<char, 96> line{};
            const auto count = std::snprintf(line.data(), line.size(), "PSH1 %.8s %s %.31s %s\n",
                request.data() + 5, CONFIG_IDF_TARGET, esp_app_get_description()->version,
                radar_ready.load(std::memory_order_relaxed) ? "ready" : "waiting");
            if (count > 0 && static_cast<std::size_t>(count) < line.size()) {
                write_usb(line.data(), static_cast<std::size_t>(count));
            }
        }
        used = 0;
        overflow = false;
    }
}
#endif

} // namespace

extern "C" void app_main() {
    configure_uart();
    // Let the radar finish booting if powered by the same connection.
    vTaskDelay(pdMS_TO_TICKS(750));
    constexpr std::array<std::uint8_t, 2> config_key{1, 0};
#ifdef CONFIG_PRESSENSE_DISABLE_RADAR_BLUETOOTH
    if (!send(0xff, config_key)) {
        ESP_LOGE(tag, "radar did not enter configuration mode");
        return;
    }
    constexpr std::array<std::uint8_t, 2> off{0, 0};
    if (send(0xa4, off) && send(0xa3)) {
        ESP_LOGI(tag, "radar accepted the Bluetooth disable and restart commands");
    } else {
        ESP_LOGE(tag, "radar Bluetooth commissioning failed");
    }
#else
    usb_serial_jtag_driver_config_t usb{};
    usb.tx_buffer_size = 256;
    usb.rx_buffer_size = 256;
    ESP_ERROR_CHECK(usb_serial_jtag_driver_install(&usb));
    usb_tx = xSemaphoreCreateMutex();
    ESP_ERROR_CHECK(usb_tx ? ESP_OK : ESP_ERR_NO_MEM);
    ESP_ERROR_CHECK(xTaskCreate(health_replies, "bridge-health", 3072, nullptr, 3, nullptr) ==
                    pdPASS ? ESP_OK : ESP_ERR_NO_MEM);

    // Keep USB health independent of the UART. The radar can lose its
    // volatile engineering mode without resetting the USB bridge.
    constexpr auto stale = pdMS_TO_TICKS(2500);
    constexpr auto backoff = pdMS_TO_TICKS(1500);
    constexpr auto read_window = pdMS_TO_TICKS(250);
    constexpr auto error_pause = pressense::bridge_read_error_pause(pdMS_TO_TICKS(25));
    pressense::BridgeRecovery recovery(stale, backoff);
    pressense::BasicModeQualification basic_mode(pdMS_TO_TICKS(400), pdMS_TO_TICKS(250));
    pressense::RadarParser parser;
    std::array<std::uint8_t, 128> input{};
    const auto configure_engineering = [&] {
        // Do not interpret delayed or partial packets from the previous
        // receive epoch as evidence that the new handshake succeeded.
        parser.reset();
        basic_mode.reset();
        auto configured = false;
        if (uart_flush_input(radar_port) == ESP_OK && send(0xff, config_key)) {
            const auto engineering = send(0x62);
            const auto ended = send(0xfe);
            configured = engineering && ended;
        }
        recovery.finished_attempt(xTaskGetTickCount(), configured);
    };
    const auto expire_epoch = [&] {
        if (recovery.expire(xTaskGetTickCount(), parser)) {
            basic_mode.reset();
            radar_ready.store(false, std::memory_order_relaxed);
        }
    };
    for (;;) {
        if (!recovery.listen_for_reports()) {
            if (recovery.should_attempt(xTaskGetTickCount())) {
                configure_engineering();
            } else {
                vTaskDelay(read_window);
            }
            continue;
        }
        const auto first = uart_read_bytes(radar_port, input.data(), 1, read_window);
        if (first == 1) {
            std::size_t queued = 0;
            int extra = 0;
            if (uart_get_buffered_data_len(radar_port, &queued) == ESP_OK && queued != 0) {
                extra = uart_read_bytes(radar_port, input.data() + 1,
                                        std::min(queued, input.size() - 1), 0);
            }
            // The read can span the freshness deadline. Discard any old
            // parser prefix before using newly delivered bytes as evidence.
            expire_epoch();
            if (extra < 0) {
                parser.reset();
                basic_mode.reset();
                vTaskDelay(error_pause);
            } else if (recovery.listen_for_reports()) {
                const auto bytes = Bytes(input.data(), 1 + extra);
                for (const auto byte : bytes) {
                    const auto decoded = parser.push_decode(byte);
                    if (decoded.discarded) basic_mode.reset();
                    if (const auto& report = decoded.engineering) {
                        basic_mode.reset();
                        const auto was_ready = recovery.ready();
                        recovery.accepted_report(xTaskGetTickCount());
                        if (!was_ready) radar_ready.store(true, std::memory_order_relaxed);
                        write_usb(report->wire.data(), report->wire.size());
                    } else if (decoded.basic && recovery.ready() && basic_mode.observe(xTaskGetTickCount()) &&
                               recovery.confirm_basic_mode()) {
                        basic_mode.reset();
                        radar_ready.store(false, std::memory_order_relaxed);
                    }
                }
            }
        } else if (first < 0) {
            parser.reset();
            basic_mode.reset();
            vTaskDelay(error_pause);
        }
        expire_epoch();
        // During recovery, let fresh reports cancel the retry. The radar can
        // be sending engineering frames even when its final ACK was lost.
        if (recovery.should_attempt(xTaskGetTickCount())) configure_engineering();
    }
#endif
}
