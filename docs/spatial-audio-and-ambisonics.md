# Пространственный звук и Ambisonics

Этап `spatial-audio-and-ambisonics` закрывает U16. Пространственная сцена
остаётся отдельным project-level описанием поверх существующих mixer buses и
входит в тот же `ExecutionSnapshot`, что ноты, assets, mixer и plugin graph.

## `spatial.mcore`

Файл необязателен. При его отсутствии результат проходит старый stereo-путь без
пространственного кодирования:

```text
spatial.mcore absent -> exact post-master stereo passthrough
```

Явная сцена содержит один decoder и от одной до 32 post-fader bus sources:

```text
decoder ambisonic-foa
source low bus:low azimuth=-55 elevation=-10 gain=1
source high bus:high azimuth=65 elevation=25 gain=0.75
```

В текущей малой грамматике `azimuth`, `elevation` и `gain` записываются конечным
десятичным числом. Диапазоны:

- azimuth: `-180..180` градусов;
- elevation: `-90..90` градусов;
- gain: `0..4`;
- source bus должна существовать в подготовленном mixer graph.

Source снимается после gain/pan своей шины. Если source ссылается на
`bus:master`, используется post-master сигнал после U12 plugin graph. Другие
внутренние buses пространственно кодируются непосредственно из post-fader tap;
stereo post-master плагины к ним не применяются.

## Внутренний формат

`PreparedSpatialScene` в scheduler заранее разрешает bus ID в числовые индексы и вычисляет коэффициенты
FOA. Runtime использует AmbiX: ACN channel order и SN3D normalization.

```text
W = signal * gain / sqrt(2)
X = signal * gain * cos(elevation) * cos(azimuth)
Y = signal * gain * cos(elevation) * sin(azimuth)
Z = signal * gain * sin(elevation)
```

Для записи FOA порядок каналов: `W, Y, Z, X`.

Стереосигнал source перед кодированием сводится в mono как
`0.5 × (left + right)`. Это явная граница первого U16: ширина отдельной bus пока
не переносится в Ambisonics как два независимых emitter.

## Decoders

| Значение | Каналы | Порядок |
| --- | ---: | --- |
| `stereo` | 2 | left, right |
| `binaural` | 2 | left ear, right ear |
| `ambisonic-foa` | 4 | W, Y, Z, X |
| `surround-5.1` | 6 | FL, FR, FC, LFE, SL, SR |

`stereo` и `surround-5.1` используют фиксированные virtual-speaker matrices.
Первый `binaural` decoder — детерминированная allocation-stable FOA-to-ear
матрица, а не HRTF convolution. LFE в 5.1 намеренно равен нулю: автоматический
bass management не входит в музыкальный документ.

## Realtime и offline

`mcore-engine` заранее выделяет:

- post-fader frame block для каждого spatial source;
- два временных post-master plugin channels;
- до шести output channel blocks.

На каждом sample mixer заканчивает обычную маршрутизацию, engine копирует
только выбранные post-fader taps, затем выполняет фиксированное FOA encode и
матрицу decoder. В callback нет trig, строкового поиска, изменения размеров
контейнеров или выделения памяти.

PipeWire получает interleaved raw `f32` с 2, 4 или 6 channels. JACK boundary
пока остаётся stereo и заранее отклоняет 4/6-channel decoder. Offline renderer
использует тот же `SineEngine::process_interleaved` и пишет classic RIFF/WAV с
выбранным числом channels.

`live` допускает изменения score при неизменном `spatial.mcore`. Изменение
числа sources, decoder или геометрии требует restart: output buffers и backend
channel geometry создаются до audio callback.

## Нормативный пример

```bash
cargo run -p mcore-cli -- check examples/spatial-orbit
cargo run -p mcore-cli -- render examples/spatial-orbit \
  --output /tmp/spatial-orbit.wav
python3 tools/check_spatial_audio.py
```

Интеграционная проверка рендерит одну сцену через stereo, binaural, FOA и 5.1,
проверяет WAV channel count и подтверждает, что stereo и binaural дают разные
данные. Это тот же snapshot/engine path, который использует PipeWire renderer.

## Ограничения первого U16

- только first-order Ambisonics;
- emitter position статична на весь snapshot, без automation;
- binaural без HRTF datasets и convolution;
- classic WAV не содержит Ambisonics metadata chunk или channel mask;
- JACK только stereo;
- нет speaker calibration, distance attenuation, doppler и room model;
- stereo CLAP chain не становится автоматически multichannel plugin graph.
