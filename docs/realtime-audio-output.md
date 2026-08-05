# Realtime audio output

Этап `realtime-audio-output` впервые делает MCORE слышимым через Linux
аудиосистему. Последующий этап `hot-reload` переиспользует этот transport, но
по-прежнему не добавляет запись, сэмплер, плагины или микшер.

## Поток данных

```mermaid
flowchart LR
    A["ProjectDocument"] --> B["ExecutionSnapshot"]
    B --> C["SineEngine"]
    C --> D["RealtimeRenderer"]
    D --> E["PipeWire pw-cat"]
    D --> F["JACK callback"]
```

Проект, parser и scheduler завершают работу до открытия звукового потока.
Backend получает готовый `RealtimeRenderer`, а не путь к файлу и не исходный
код.

## Общий контракт backend

`OutputBackend` сообщает фактические:

- тип и реализацию backend;
- sample rate;
- число frames в блоке.

После этого CLI строит `ExecutionSnapshot` именно для фактического sample rate.
Метод `play` принимает готовый renderer и атомарный Stop token. Поэтому
PipeWire/JACK не зависят от project/language слоя.

| Backend | Реализация | Геометрия | Underrun |
| --- | --- | --- | --- |
| PipeWire | raw interleaved 2/4/6-channel `f32` через `pw-cat` | MCORE задаёт rate, block size и decoder channels | блок готовился/передавался дольше своей длительности |
| JACK | прямой process callback через feature `jack-backend` | задаётся сервером; явный запрос только проверяется | настоящий JACK xrun callback |

`auto` сначала выбирает PipeWire, если в `PATH` найден `pw-cat` или `pw-play`.
Если их нет, он пробует JACK только в сборке с feature `jack-backend`.

## Запуск

Один проход через основной backend:

```bash
cargo run -p mcore-cli -- play examples/first-pulse
```

Явные параметры:

```bash
cargo run -p mcore-cli -- play examples/first-pulse \
  --backend pipewire \
  --sample-rate 48000 \
  --block-size 256 \
  --voices 64
```

Непрерывный цикл до Enter:

```bash
cargo run -p mcore-cli -- play examples/first-pulse --loop
```

JACK:

```bash
cargo run -p mcore-cli --features jack-backend -- \
  play examples/first-pulse --backend jack
```

Для сборки JACK feature нужны `pkg-config`/`pkgconf` и JACK metadata. На
Manjaro/Arch их обычно дают `pkgconf` и один из несовместимых друг с другом
поставщиков API: `pipewire-jack` либо `jack2`.


## Spatial output geometry

Без `spatial.mcore` backend получает прежний stereo output. Явный decoder
задаёт число каналов snapshot:

| Decoder | PipeWire | JACK |
| --- | --- | --- |
| `stereo` / `binaural` | 2 channels | 2 channels |
| `ambisonic-foa` | 4 auxiliary channels `W,Y,Z,X` | отклоняется до callback |
| `surround-5.1` | `FL,FR,FC,LFE,SL,SR` | отклоняется до callback |

PipeWire buffer и `pw-cat --channels/--channel-map` создаются до первого DSP
block. Изменение decoder в `live` требует restart.

## Transport

`PlaybackMode::Once`:

1. начинает с transport frame `0`;
2. обрабатывает snapshot до его максимального `end_frame`;
3. дополняет неиспользованный хвост последнего backend-блока нулями;
4. завершает backend.

`PlaybackMode::Loop`:

1. доходит до точного `end_frame`;
2. сбрасывает заранее созданный `SineEngine`;
3. продолжает заполнять тот же backend-блок с frame `0`;
4. прекращает работу после атомарного Stop.

Сброс не перечитывает проект, не вызывает parser/scheduler и не выделяет новый
пул голосов.

## Счётчики

Callback обновляет только атомарные числа. Человекочитаемая строка строится
после остановки.

| Поле | Значение |
| --- | --- |
| `blocks` | число отданных backend-блоков |
| `output_frames` | полные frames backend, включая нулевой хвост |
| `engine_frames` | frames, реально обработанные DSP |
| `underruns` | xrun JACK либо поздний producer-блок PipeWire |
| `process_errors` | отклонённые DSP-блоки |
| `started_notes` | запущенные голоса |
| `stolen_voices` | детерминированные замены голосов |
| `completed_loops` | завершённые transport-циклы |
| `applied_reloads` | применённые live-снимки |
| `boundary_fallbacks` | защитные переходы на начало блока |

Для нормативного `first-pulse` при `48000 Hz`, блоке `256` и одном проходе:

```text
1180 output blocks
302080 output frames
302000 engine frames
28 note starts
0 stolen voices
```

Разница в 80 frames — ожидаемый нулевой хвост последнего блока.

## Real-time граница

JACK callback:

- не открывает и не закрывает файлы;
- не печатает;
- не ждёт Mutex/channel;
- не строит строки;
- не меняет размер контейнеров;
- читает только готовый snapshot;
- пишет в два выданных JACK-буфера;
- использует атомики для Stop и счётчиков.

В live-режиме он дополнительно выполняет lock-free `pop` готового снимка,
переносит `Arc` и делает lock-free `push` старого снимка. Обе SPSC-очереди
имеют фиксированную ёмкость и выделяются до активации callback.

PipeWire-вариант текущего этапа не внедряет FFI callback в MCORE: `pw-cat`
владеет соединением с PipeWire. MCORE выделяет три буфера до цикла, затем
только считает DSP, interleave и пишет raw frames. Блокирующая pipe-запись не
попадает в callback MCORE.

## Ошибки

- отсутствие `pw-cat` даёт явную ошибку выбора backend;
- отсутствие JACK feature сообщает точную команду пересборки;
- недоступный JACK server не запускается MCORE автоматически;
- несовпадение явно запрошенной и серверной JACK geometry отвергается;
- исчезновение JACK callback на две секунды считается остановкой backend;
- DSP-ошибка заполняет JACK-буфер нулями и сигнализируется обычному потоку;
- ненулевой код завершения `pw-cat` превращается в ошибку playback.

Никакая из этих ошибок не включает внешний аудиовход и не пытается менять
системную конфигурацию сервера.

## Связь с hot reload

`mcore play` остаётся простым однократным или loop-воспроизведением одного
снимка. `mcore live` запускает тот же backend и `RealtimeRenderer`, но
подключает фоновый compiler worker и безопасный канал смены снимков. Полный
контракт описан в [`hot-reload.md`](hot-reload.md).
