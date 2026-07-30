# MCORE

**Music Computational Orchestration and Rhythmic Engine** — Linux-first
музыкальная среда на Rust для микротональности, полиритмии, алгоритмической
композиции и других экспериментальных способов работы со звуком.

MCORE не строится как копия FL Studio. Основа проекта — единый музыкальный
документ, который можно будет редактировать кодом, графическими редакторами и
другими представлениями без появления нескольких расходящихся версий одной
композиции.

## Текущее состояние

Репозиторий завершил первый выбранный вертикальный срез U этапом
`mixer-automation`, а затем закрыл U02 этапом `offline-wav-render`.

Уже есть:

- Cargo workspace из десяти изолированных слоёв;
- точные сокращённые дроби для времени, темпа и интервалов;
- независимые музыкальные часы и связи между ними;
- высота как ступень строя, отношение/центы или частота, а не MIDI `0..127`;
- несколько строев внутри одного документа;
- стабильные читаемые ID;
- сущности проекта: события, дорожки, инструменты, шины, посылы и automation
  lanes;
- проверка ссылок, дубликатов и циклов;
- строгая загрузка `mcore.toml` и безопасного входного `.mcore`;
- рабочий гибридный язык с `tuning`, `clock`, `instrument`, `track`, `note`,
  `rest`, `seq`, `let`, `play`, `repeat` и `stretch`;
- конкретное синтаксическое дерево, сохраняющее комментарии и пробелы;
- диагностика с путём, диапазоном, строкой, столбцом и фрагментом исходника;
- сборка проверенного `ProjectDocument`;
- `mcore check` и polling-watcher для внешнего редактора;
- сохранение предыдущего исправного документа при ошибочной правке;
- сворачивание цепочек независимых часов в точное sample-расписание;
- отдельное округление каждой исходной границы без накопления ошибки;
- разрешение ступеней 19-EDO и других domain-высот в частоты;
- полифонический sine-синтезатор с предвыделенным пулом голосов;
- детерминированный voice stealing;
- headless backend и команда `mcore probe` для проверки DSP без
  аудиоустройства;
- общий transport и trait выходного backend;
- реальное stereo-воспроизведение через PipeWire (`pw-cat`);
- альтернативный JACK callback, включаемый feature `jack-backend`;
- `mcore play`, однократное воспроизведение и `--loop` с остановкой по Enter;
- выбор sample rate/block size для PipeWire и строгая проверка серверной
  геометрии JACK;
- атомарные счётчики блоков, frames, underrun, нот, циклов и voice stealing;
- `mcore live` для работы во внешнем редакторе во время звучания;
- фоновая компиляция и построение нового неизменяемого снимка;
- точное применение на следующем блоке, доле, такте или цикле часов;
- lock-free передача нового снимка и возврат старого из звукового потока;
- сохранение активного звука при ошибочной правке;
- схлопывание нескольких ожидающих правок до самой свежей исправной;
- master, channel, group и aux-шины с gain/pan;
- основные выходы, обычные посылы и явно задержанные feedback-посылы;
- стабильное преобразование путей `bus.parameter` в числовые адреса до
  звукового потока;
- несколько аддитивных automation lanes на одном gain/pan-параметре;
- точная музыкальная сетка automation, преобразуемая в sample-time
  планировщиком;
- предвыделенный mixer runtime без строкового поиска, блокировок и выделений в
  callback;
- счётчик защитного ограничения feedback;
- отдельный `mcore-render`, использующий тот же synth/mixer DSP;
- команда `mcore render` без аудиоустройства;
- потоковый stereo WAV `float32` и `pcm16`;
- точная длина timeline и управляемый хвост feedback;
- peak/RMS, overload/clipping и checksum рендера;
- безопасная временная запись и атомарная публикация готового файла.

Первый выбранный рабочий срез U завершён, U02 также закрыт. Следующий этап —
общий application API и минимальный графический редактор одного типа. Полная
очередь U02, U08 и U10–U16 теперь явно зафиксирована в roadmap.

## Быстрая проверка

Требуется Rust `1.85` или новее.

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test --workspace --all-targets
python3 tools/check_contracts.py
cargo run -p mcore-cli -- contracts
cargo run -p mcore-cli -- check examples/first-pulse
cargo run -p mcore-cli -- probe examples/first-pulse
cargo run -p mcore-cli -- render examples/first-pulse \
  --output /tmp/mcore-first-pulse.wav
```

## Офлайн-рендер

По умолчанию команда создаёт `examples/first-pulse/render.wav` как stereo
IEEE float32:

```bash
cargo run -p mcore-cli -- render examples/first-pulse
```

Явный PCM16-файл с секундой хвоста при `48000 Hz`:

```bash
cargo run -p mcore-cli -- render examples/first-pulse \
  --output /tmp/first-pulse.wav \
  --format pcm16 \
  --sample-rate 48000 \
  --block-size 256 \
  --voices 64 \
  --tail-frames 48000
```

Рендер использует те же scheduler, sine engine, mixer, automation и feedback,
что realtime-путь. Последний неполный аппаратный блок не дополняется нулями:
для нормативного проекта записывается ровно `302000` frames. Существующий файл
сохраняется, пока пользователь явно не передал `--force`.

`float32` не обрезает samples выше `1`; `pcm16` ограничивает их и сообщает
число clipping. Оба режима показывают peak, RMS и checksum. Хвост по умолчанию
нулевой и задаётся точно через `--tail-frames`.

## Настоящее воспроизведение

Для основного пути в `PATH` нужен `pw-cat`, а PipeWire и WirePlumber должны
работать в пользовательской сессии:

```bash
cargo run -p mcore-cli -- play examples/first-pulse
```

Явный выбор геометрии и бесконечный цикл:

```bash
cargo run -p mcore-cli -- play examples/first-pulse \
  --backend pipewire --sample-rate 48000 --block-size 256 --voices 64 --loop
```

При `--loop` Enter отправляет transport запрос Stop. Без `--loop` композиция
завершается на последней границе события.

JACK является необязательной сборочной feature. На Manjaro/Arch для сборки
нужны `pkgconf` и один поставщик JACK API — обычно `pipewire-jack` либо
`jack2`:

```bash
cargo run -p mcore-cli --features jack-backend -- \
  play examples/first-pulse --backend jack
```

JACK-сервер владеет sample rate и block size. Если эти параметры переданы
явно, MCORE требует точного совпадения и не меняет глобальную настройку сервера.

## Живое редактирование

Запустить непрерывное воспроизведение и watcher:

```bash
cargo run -p mcore-cli -- live examples/first-pulse
```

Команда использует внешний редактор, автоматически проверяет сохранённые
`.mcore`-файлы и по умолчанию применяет исправную версию на следующем такте
первых корневых часов. Enter останавливает live-сессию.

Другие границы:

```bash
# Начало следующего backend-блока.
cargo run -p mcore-cli -- live examples/first-pulse --apply block

# Следующая доля выбранных часов.
cargo run -p mcore-cli -- live examples/first-pulse --apply beat:five

# Следующий цикл часов clock:five.
cargo run -p mcore-cli -- live examples/first-pulse --apply cycle:five
```

Допустимые значения: `block`, `beat[:CLOCK]`, `bar[:CLOCK]` и
`cycle:CLOCK`. Короткое имя `five` превращается в `clock:five`; полный ID тоже
принимается. `beat` и `bar` без ID используют первые корневые часы проекта.

Синтаксическая, domain- или scheduler-ошибка печатается в журнал, но активный
снимок продолжает играть. Если до музыкальной границы сохранено несколько
исправных версий, MCORE оставляет последнюю. Старый снимок освобождается
фоновым потоком только после подтверждения звукового потока.

Отдельная команда без аудиовывода остаётся полезна для проверки watcher:

```bash
cargo run -p mcore-cli -- watch examples/first-pulse
```

Исправный файл заменяет последний документ целиком. Ошибочная версия показывает
диагностику и не уничтожает предыдущую.

Headless-проба запускает реальный scheduler и sine-DSP, но не создаёт WAV:

```bash
cargo run -p mcore-cli -- probe examples/first-pulse \
  --sample-rate 48000 --block-size 256 --voices 64
```

Команда показывает sample-границы, числовые адреса параметров, размер
задержанных маршрутов, частоты, peak, RMS и checksum. Одинаковый проект при
одинаковых параметрах даёт одинаковую последовательность блоков.

## Структура

```text
crates/
  mcore-audio/     transport, PipeWire/JACK output и realtime-счётчики
  mcore-domain/    точная музыкальная модель, не зависящая от UI и аудио
  mcore-engine/    предвыделенные sine-голоса и headless DSP backend
  mcore-language/  CST, парсер и сборка музыкального документа
  mcore-live/      фоновая компиляция и безопасный обмен снимками
  mcore-mixer/     предвыделенный DSP-граф шин и automation
  mcore-project/   manifest, безопасная загрузка папки и watcher
  mcore-render/    потоковый атомарный WAV через общий DSP-путь
  mcore-scheduler/ точное sample-расписание и execution snapshot
  mcore-cli/       консольная точка входа
docs/
  architecture.md
  hot-reload.md
  language-v0.md
  language-direction.md
  mixer-automation.md
  offline-wav-render.md
  product-contract.md
  project-format-v0.md
  realtime-audio-output.md
  realtime-safety.md
  roadmap.md
  scheduler-and-synth.md
examples/
  first-pulse/     исполняемый нормативный текстовый проект
```

## Неподвижные границы

- Linux является первой платформой.
- Проект работает локально, без обязательного аккаунта, сервера и телеметрии.
- Встроенного ИИ, обученных моделей и функции «сочини за меня» нет.
- Импорт готовых аудиофайлов в будущем допустим, внешний аудиовход не входит в
  продукт.
- Физические MIDI-контроллеры и CV/Gate не входят в продукт; внутренние MIDI- и
  MPE-представления при этом допустимы.
- Звуковое ядро не зависит от будущего GUI.
- В звуковом callback запрещены файловые операции, блокировки и выделение памяти.

Подробный срез решений находится в
[`docs/product-contract.md`](docs/product-contract.md), а порядок работ — в
[`docs/roadmap.md`](docs/roadmap.md).

## Лицензия

Цель проекта — открытый исходный код. Конкретная лицензия ещё не выбрана; до
первого публичного релиза в репозитории должен появиться файл `LICENSE`.
