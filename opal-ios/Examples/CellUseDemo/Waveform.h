#pragma once
#include <stdint.h>
#include <stddef.h>

// Written only by the 48 kHz capture callback. Each 20 ms of PCM contributes
// one four-bit RMS level. No audio samples leave the callback for metering.
typedef struct {
    uint64_t energy;
    uint32_t count;
    uint32_t sequence;
    uint32_t levels;
} Waveform;

static inline uint64_t waveformAppend(Waveform *wave, const int16_t *samples, size_t count) {
    // Approximately -55 to -20 dBFS in 5 dB steps, expressed as PCM amplitudes.
    static const uint32_t thresholds[] = {58,104,184,328,583,1036,1843,3277};
    for (size_t i = 0; i < count; ++i) {
        int32_t x = samples[i];
        wave->energy += (uint64_t)(x*x);
        if (++wave->count == 960) {
            uint32_t power = (uint32_t)(wave->energy / 960);
            uint32_t level = 0;
            while (level < 8 && power >= thresholds[level]*thresholds[level]) ++level;
            wave->levels = ((wave->levels << 4) | level) & 0xfffff;
            ++wave->sequence;
            wave->count = 0;
            wave->energy = 0;
        }
    }
    return ((uint64_t)wave->sequence << 32) | wave->levels;
}
