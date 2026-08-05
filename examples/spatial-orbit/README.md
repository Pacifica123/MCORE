# Spatial Orbit

Эталон U16. `spatial.mcore` забирает post-fader signal шин `low` и `high`,
кодирует их в first-order Ambisonics AmbiX и явно выбирает decoder.

Поддерживаемые decoder:

- `stereo` — виртуальная пара ±30°;
- `binaural` — фиксированная first-order ear projection без индивидуального HRTF;
- `ambisonic-foa` — четыре WAV/PipeWire-канала `W, Y, Z, X` в ACN/SN3D;
- `surround-5.1` — `FL, FR, FC, LFE, SL, SR`, где LFE намеренно остаётся нулевым.

Без `spatial.mcore` MCORE сохраняет прежний точный stereo passthrough.
