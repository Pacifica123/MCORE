# Офлайн-рендер WAV

Этап `offline-wav-render` закрывает U02 и даёт MCORE первый переносимый
звуковой результат без PipeWire, JACK и работающего аудиоустройства.

## Команда

По умолчанию создаётся `PROJECT/render.wav` в формате IEEE float32. Без
`spatial.mcore` это stereo:

```bash
cargo run -p mcore-cli -- render examples/first-pulse
```

Явный результат и PCM16:

```bash
cargo run -p mcore-cli -- render examples/first-pulse \
  --output /tmp/first-pulse.wav \
  --format pcm16 \
  --sample-rate 48000 \
  --block-size 256 \
  --voices 64 \
  --tail-frames 48000
```

Существующий файл не меняется. Для осознанной замены нужен `--force`.
Указанный каталог уже должен существовать, а имя результата обязано
заканчиваться на `.wav`.

## Один DSP-путь

`mcore-render` получает готовый `ExecutionSnapshot` и запускает общий
synth/sampler engine. Поэтому офлайн-файл проходит тот же путь:

```text
ProjectDocument + assets/plugins/spatial -> scheduler -> synth/sampler -> mixer -> plugin graph -> FOA/decoder -> WAV
```

Отдельного «упрощённого экспортного синтезатора» нет. Автоматизация, числовая
маршрутизация, посылы, feedback delay, pan, voice stealing и
`PreparedPluginGraph` и `PreparedSpatialScene` проходят тот же
`SineEngine::process_interleaved`, что и
realtime-воспроизведение с теми же sample rate, block size и лимитом голосов.
Отдельного offline plugin graph нет. В отличие от callback, renderer может
ждать текущий ответ host-процесса в обычном потоке; ожидание ограничено пятью
секундами, после чего узел отключается и остаётся dry bypass до конца сессии.

Block size является частью mixer snapshot: задержка `N block` намеренно меняет
физическую длину при другой геометрии. Для сравнения realtime и offline нужно
передавать одинаковый `--block-size`.

## Длина

Timeline начинается на frame `0` и заканчивается на точной последней границе
события. Рендер не записывает нулевой padding, которым realtime backend
дополняет остаток последнего аппаратного блока.

`--tail-frames N` добавляет ровно `N` DSP-frames после timeline. В этом
интервале новые ноты уже не запускаются, но delayed/feedback маршруты продолжают
обрабатываться. По умолчанию хвост равен нулю: MCORE не угадывает за пользователя
момент, когда обратную связь следует считать достаточно тихой.

Для нормативного `first-pulse` при `48000 Hz`:

```text
timeline:      302000 frames
float32 data:  2416000 bytes
float32 file:  2416056 bytes
```

## Форматы

| Имя CLI | WAV | Поведение |
| --- | --- | --- |
| `float32` / `f32` | 2/4/6-channel IEEE float, 32 bit | сохраняет значения выше `1`; формат по умолчанию |
| `pcm16` / `s16` | 2/4/6-channel signed PCM, 16 bit | округляет к ближайшему целому и ограничивает диапазон |

Дизеринг и нормализация не выполняются. Отчёт всегда показывает настоящий
`peak`, RMS и количество samples вне диапазона `-1..1` (`overload`). Для
`pcm16` такие samples дополнительно учитываются как `clipped`; float32 их не
обрезает.

## Запись файла

Файл пишется последовательно небольшими DSP-блоками. В памяти не хранится вся
композиция.

1. До запуска проверяется точный размер classic RIFF/WAV.
2. В каталоге результата создаётся уникальный временный файл.
3. Заголовок и interleaved decoder samples записываются и синхронизируются.
4. Только успешный полный файл публикуется под итоговым именем.
5. При любой ошибке временный файл удаляется, существующий результат остаётся
   нетронутым.

Без `--force` публикация использует атомарное создание нового имени и не
перезаписывает гонкой уже появившийся файл. С `--force` Linux `rename` атомарно
заменяет прежний WAV.

## Повторяемость и отчёт

При одном проекте, сборке MCORE и одинаковых параметрах повторные рендеры
побайтно совпадают. В заголовок не попадают время запуска, случайный UUID или
путь машины. Итоговый `checksum` считается по закодированным audio data, а не
по временному имени.

Отчёт также содержит:

- timeline, tail и общее число frames;
- размер data и всего файла;
- peak и RMS;
- overload и clipping;
- число запущенных нот;
- voice stealing;
- feedback clamps.
- plugin processed/bypassed/failed calls.

Битовая идентичность между разными архитектурами CPU или реализациями
математической библиотеки пока не объявлена контрактом.

## Ограничения первого варианта

- только 2, 4 или 6 channels выбранного U16 decoder;
- только `float32` и `pcm16`;
- classic RIFF/WAV меньше 4 GiB, без RF64/W64;
- один master-файл, без stem export;
- без BWF/iXML, Ambisonics metadata chunk и WAVEFORMATEXTENSIBLE channel mask;
- без встроенной нормализации и dithering;
- project-local sampler входит в тот же master-файл; stem export пока
  отсутствует.
