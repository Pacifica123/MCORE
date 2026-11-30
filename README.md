# MCORE

[Написать инструмент и партитуру: параметры, четыре тембра, пример 19-EDO](docs/instrument-cookbook.md)


**Music Computational Orchestration and Rhythmic Engine** — Linux-first
музыкальная среда на Rust для микротональности, полиритмии, алгоритмической
композиции и других экспериментальных способов работы со звуком.

MCORE не строится как копия FL Studio. Основа проекта — единый музыкальный
документ, который можно будет редактировать кодом, графическими редакторами и
другими представлениями без появления нескольких расходящихся версий одной
композиции.

## Текущее состояние

MVP-roadmap завершён целиком: U01–U16 закрыты на уровне зафиксированных
критериев, включая финальный U13 `editable-3d-music-view`. Текущая версия
workspace — `0.1.0-mvp`. Следующая граница — `0.2.0-alpha.0`; план находится
в `docs/roadmap-alpha-v0.md`.

Уже есть:

- Cargo workspace из девятнадцати изолированных слоёв;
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
- общий `mcore-application` со структурированными командами и revision guard;
- source-preserving изменения, undo/redo, защита от внешней перезаписи и
  атомарный save;
- команда `mcore editor` и локальный графический Pattern Editor без отдельной
  копии композиции;
- безопасный каталог project-local WAV, потоковый PCM16/float32 decoder и
  resampling до запуска звука;
- первый `builtin.sampler(asset: ...)`, работающий через существующие mixer,
  automation, realtime и offline пути;
- адресуемые `event ... at ... from ... = note(...)` с происхождением;
- материализация генератора в новый независимый track, графическое изменение и
  удаление событий;
- один конечный arrangement graph с секциями, условными переходами и
  ограниченными повторами;
- выбор `--route` для play/live/probe/render и заранее развёрнутый список
  посещений без обхода графа в callback;
- команда `mcore capture-loop`, post-fader tap master/выбранной bus и
  немедленный возврат заранее выделенного RAM-буфера в mixer;
- прямое превращение capture buffer в sampler asset без чтения файла;
- необязательный атомарный project-local float32 WAV после остановки.
- необязательный `plugins.mcore` и единый prepared post-master plugin graph;
- отдельный `mcore-plugin-host`, являющийся единственной зоной стороннего CLAP
  ABI и `unsafe`;
- bounded SPSC bridge без ожидания процесса в callback;
- block-delayed dry bypass в realtime при missing/crashed/late plugin;
- числовые plugin processed/bypassed/failed diagnostics в realtime, headless и
  WAV-отчётах;
- явная фиксация note precision и предупреждение о потере microtonal/sample-time
  точности для MIDI1/none adapters;
- тестовый `mcore-reference-clap` и сквозная protocol/fail-open проверка.
- необязательный `spatial.mcore` с post-fader bus sources;
- заранее подготовленный FOA AmbiX encoder без trig в callback;
- явные stereo, binaural, `ambisonic-foa` и `surround-5.1` decoders;
- interleaved 2/4/6-channel PipeWire и offline WAV через один engine path;
- точный stereo passthrough для проектов без spatial manifest;
- нормативный `examples/spatial-orbit` и сквозная U16-проверка;
- project-local `view3d.mcore` с назначением time/degree/duration/velocity/pan
  на X/Y/Z/size/color;
- перспективный Canvas 3D-view без отдельной копии score;
- выбор точки по тому же event ID, прямое X/Y-перемещение и точное изменение
  position/degree/duration/velocity/pan через `mcore-application`.

U11 и U15 завершены последовательно в одном срезе. U12 добавил prepared
plugin graph, изолированный CLAP host-process и fail-open bypass. U16 добавил
project-level spatial scene, FOA AmbiX encode и явный stereo, binaural, FOA
либо 5.1 decoder. U13 закрыл первый MVP редактируемой 3D-проекцией. LV2
остаётся ближайшим расширением U12 boundary в Alpha v0; VST3 не входит в
Alpha v0, поскольку исходная маска J02 была `0`.

## Быстрая проверка

Требуется Rust `1.85` или новее.

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test --workspace --all-targets
python3 tools/check_contracts.py
python3 tools/check_application_workflow.py
python3 tools/check_arrangement_capture.py
python3 tools/check_plugin_hosting.py
python3 tools/check_spatial_audio.py
python3 tools/check_editable_3d.py
cargo run -p mcore-cli -- contracts
cargo run -p mcore-cli -- check examples/first-pulse
cargo run -p mcore-cli -- probe examples/first-pulse
cargo run -p mcore-cli -- probe examples/nonlinear-pulse --route full
cargo run -p mcore-cli -- check examples/plugin-fail-open
cargo run -p mcore-cli -- probe examples/plugin-fail-open
cargo run -p mcore-cli -- check examples/spatial-orbit
cargo run -p mcore-cli -- render examples/first-pulse \
  --output /tmp/mcore-first-pulse.wav
```

## Графический Pattern Editor

```bash
cargo run -p mcore-cli -- editor examples/first-pulse
```

Команда поднимает только локальный `127.0.0.1:3210`, открывает страницу через
`xdg-open` и не отправляет проект наружу. `--no-open` оставляет запуск браузера
пользователю, `--port N` меняет порт.

Pattern Editor показывает результат процедурных дорожек, но не выдаёт его за
обычные вручную созданные ноты. Кнопка Materialize создаёт отдельную дорожку с
явными событиями и происхождением. После этого степень ноты можно изменить или
событие можно удалить; Undo/Redo и Save проходят через `mcore-application`.
Gain шин редактируется тем же API даже до материализации.

Для проекта с arrangement graph тот же API отдаёт секции и переходы. Pattern
Editor показывает их read-only: браузер не держит вторую модель графа.

## Sampler и аудиоассеты

Каталог объявляется прямо в `.mcore`, а путь остаётся относительным папке
проекта:

```text
audio glass_hit = wav("assets/glass-hit.wav")
instrument glass_sampler = builtin.sampler(asset: glass_hit)
```

Поддержаны mono/stereo WAV PCM16 и IEEE float32. Файл должен быть обычным
несимвольным `.wav` внутри проекта и не превышать защитные лимиты. Decoder
читает его последовательно, а stereo-буфер и нужный sample rate готовятся в
обычном потоке до создания `ExecutionSnapshot`. Первый sampler играет ассет
однократно на естественной скорости; высота ноты пока не меняет скорость.

## Нелинейная аранжировка

`examples/nonlinear-pulse` содержит один конечный graph с двумя явными
траекториями:

```bash
cargo run -p mcore-cli -- probe examples/nonlinear-pulse --route full
cargo run -p mcore-cli -- probe examples/nonlinear-pulse --route sparse
cargo run -p mcore-cli -- play examples/nonlinear-pulse --route sparse
```

`full` проходит `intro → drive → drive → ending`, `sparse` —
`intro → sparse → ending`. Scheduler проверяет ссылки, достижимость, DAG и
ограниченные self-repeat, затем разворачивает выбранный путь в обычное
sample-расписание. Callback не интерпретирует условия и не обходит graph.

## Захват шины и live-loop

```bash
cargo run -p mcore-cli -- capture-loop examples/nonlinear-pulse \
  --route full \
  --bus music \
  --return-bus master \
  --clock main \
  --beats 4 \
  --output captured-loop.wav
```

Записывается post-fader stereo сигнал только внутренней шины. Буфер целиком
выделяется до запуска; после последнего capture sample он со следующего sample
циклически входит в return bus через обычный mixer. Enter останавливает
transport. Готовый буфер напрямую становится `PreparedAudioAsset`; WAV
необязателен и записывается атомарно только после остановки. Существующий файл
требует `--force`.

## Хостинг плагинов

Необязательный `plugins.mcore` задаёт линейную post-master цепь:

```text
plugin prism clap "plugins/prism.clap" "org.example.prism"
plugin legacy lv2 "plugins/legacy.so" "urn:example:legacy" precision=midi1
```

Manifest переводится в `PreparedPluginGraph` до запуска звука и входит в тот же
`ExecutionSnapshot`, который используют `probe`, `render`, `play` и `live`.
Основной процесс не открывает сторонние `.clap`: каждый исполняемый CLAP-узел
получает отдельный `mcore-plugin-host`. Callback обменивается с worker через
заранее выделенные bounded SPSC-очереди и никогда не ждёт child-процесс.

Host должен лежать рядом с основным бинарником либо задаваться переменной
`MCORE_PLUGIN_HOST`; release-пакет обязан устанавливать оба executable.

Отсутствующий, поздний или упавший узел не отменяет загрузку проекта. В
realtime он остаётся в graph как block-delayed dry bypass; offline renderer
ждёт текущий ответ вне callback с ограниченным timeout и затем также уходит в
dry bypass. Отчёты показывают `plugin processed/bypassed/failed`.
Нормативный негативный пример:

```bash
cargo run -p mcore-cli -- check examples/plugin-fail-open
cargo run -p mcore-cli -- probe examples/plugin-fail-open
cargo run -p mcore-cli -- check examples/spatial-orbit
```

U12 исполняет stereo CLAP effects. LV2/VST3 уже распознаются как adapter kinds,
но до собственных adapters намеренно работают fail-open. `precision=midi1` и
`precision=none` печатают явное предупреждение о потере микротональной и
sample-time точности. Изменение plugin graph во время `live` требует рестарта,
поскольку process creation и ABI init запрещены в callback.

Подробный контракт: [`docs/plugin-hosting.md`](docs/plugin-hosting.md).


## Пространственная сцена

Необязательный `spatial.mcore` связывает post-fader mixer buses с неподвижными
источниками и выбирает output decoder:

```text
decoder ambisonic-foa
source low bus:low azimuth=-55 elevation=-10 gain=1
source high bus:high azimuth=65 elevation=25 gain=0.75
```

Без файла сохраняется прежний post-master stereo passthrough. Явная сцена
сначала кодирует sources в FOA AmbiX ACN/SN3D, затем декодирует в `stereo`,
`binaural`, `ambisonic-foa` (`W,Y,Z,X`) либо `surround-5.1`
(`FL,FR,FC,LFE,SL,SR`). Первый binaural decoder является фиксированной
FOA-to-ear матрицей без HRTF convolution; LFE намеренно нулевой.

```bash
cargo run -p mcore-cli -- check examples/spatial-orbit
cargo run -p mcore-cli -- render examples/spatial-orbit   --output /tmp/spatial-orbit-foa.wav
```

PipeWire принимает 2/4/6-channel interleaved `f32`. JACK пока поддерживает
только stereo decoder и отклоняет другую геометрию до callback. `live` требует
restart при изменении `spatial.mcore`, поскольку source/output buffers заранее
выделены. Подробный контракт:
[`docs/spatial-audio-and-ambisonics.md`](docs/spatial-audio-and-ambisonics.md).

## Офлайн-рендер

По умолчанию команда создаёт `examples/first-pulse/render.wav` как двухканальный
IEEE float32; spatial project записывает число каналов выбранного decoder:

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

Рендер использует те же scheduler, встроенный synth/sampler engine, mixer,
automation и feedback,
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

Headless-проба запускает реальный scheduler и общий synth/sampler DSP, но не
создаёт WAV:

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
  mcore-application/ структурированные edits, history, materialize и save
  mcore-assets/    безопасный WAV-каталог и off-callback resampling
  mcore-audio/     transport, PipeWire/JACK output и realtime-счётчики
  mcore-capture/   предвыделенный post-fader bus capture и RAM-loop
  mcore-domain/    точная музыкальная модель, не зависящая от UI и аудио
  mcore-editor/    локальный HTTP shell и первый Pattern Editor
  mcore-engine/    предвыделенные synth/sampler-голоса и headless DSP backend
  mcore-language/  CST, парсер и сборка музыкального документа
  mcore-live/      фоновая компиляция и безопасный обмен снимками
  mcore-mixer/     предвыделенный DSP-граф шин и automation
  mcore-project/   manifest, безопасная загрузка папки и watcher
  mcore-render/    потоковый атомарный multichannel WAV через общий DSP-путь
  mcore-scheduler/ точное sample-расписание и execution snapshot
  mcore-spatial/   spatial manifest, FOA encode и output decoder matrices
  mcore-cli/       консольная точка входа
docs/
  application-api-and-minimal-editor.md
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
  sampler-and-audio-assets.md
  scheduler-and-synth.md
  materialize-generated-music.md
  nonlinear-arrangement-graph.md
  bus-capture-and-live-loop.md
  spatial-audio-and-ambisonics.md
examples/
  first-pulse/     исполняемый нормативный текстовый проект
  nonlinear-pulse/ две детерминированные траектории U11
```

## Неподвижные границы

- Linux является первой платформой.
- Проект работает локально, без обязательного аккаунта, сервера и телеметрии.
- Встроенного ИИ, обученных моделей и функции «сочини за меня» нет.
- Импорт готовых аудиофайлов и захват внутренних шин реализованы; внешний
  аудиовход не входит в продукт.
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

Experimental expressive synth extensions: [Expressive synthesis](docs/expressive-synthesis.md).

### Experimental physical voices (P5)

`builtin.synth(physical_voice: 1, ...)` separates score timing, performance targets and voice lifetime. See [the P5 contract](docs/physical-voice.md) and [dry violin comparison](examples/violin-lab/README.md). Run `python3 tools/render_violin_lab.py` after compiling the native CLI.

### P6 acoustic source experiment

Opt-in shared modal body and performer controls: see [P6 acoustic voice](docs/acoustic-voice.md). The P5 path remains the default.

### MCORE Physics (PH1–PH4)

Independent offline physical reference crate, not yet an audio instrument.
See [Physics contract](docs/physics/contract.md). Run
`python3 -B tools/physics/check_physics.py` for native analytic/energy
qualification. P0–P6 audio paths are unchanged.

PH2 adds [mechanical dynamics](docs/physics/mechanical-dynamics.md): linked
coordinates, modal banks, complex FRF and energy-consistent Duffing. Run
`python3 -B tools/physics/check_mechanics.py` for native synthetic qualification.

PH3 adds [distributed vibrations](docs/physics/distributed-vibrations.md):
flexible/stiff strings, pinned bars, physical point forces, centered losses
and numerical qualification via `python3 -B tools/physics/check_strings.py`.

PH4 adds [physical coupling and radiation](docs/physics/physical-coupling.md):
energy-audited two-way string/body links, radiation resistance and separate
compact-source pressure observation. Run `python3 -B tools/physics/check_coupling.py`.

### PH5 — Physical Instrument Runtime (experimental, offline)

`instrument lab = builtin.physics()` routes a PH3 string + PH2 body coupled
by PH4 into the existing mixer. Notes control forces; physical state survives
between gates. Fixed-tuned resonators are keyed by track, instrument, bus and
resolved Hz, not by note ID. The first example is a synthetic witness, not
a measured acoustic instrument. Use `mcore probe examples/physics-runtime`
or `mcore render examples/physics-runtime --tail-frames 24000 --output ph5.wav`.
See [the PH5 contract](docs/physics/instrument-runtime.md) for limits and
`python3 -B tools/physics/check_runtime.py` for native qualification.

PH6 adds a [shared-body plucked-string instrument](docs/physics/plucked-strings.md):
`instrument guitar = builtin.guitar()`. Offline persistent virtual strings with
stiff-string FDTD, prescribed unilateral contact, release, damping and common
mechanical body. `python3 -B tools/physics/check_guitar.py` runs native qualification.
For a longer 19-EDO listening witness, render `examples/physics-guitar-demo`
with `--tail-frames 96000` and a release build. It is a synthetic guitar-like model,
not a calibrated six-string instrument; no fret dynamics or retuning yet.

### PH7 — Bowed String Dynamics (laboratory)

See [PH7 contract](docs/physics/bowed-string-dynamics.md) and
[PH6 experiment context](docs/physics/experiments/ph06-observations.md).
`bow-lab` implements point stick/slip against the PH3/PH4 mechanical load;
Coulomb control and bounded velocity weakening are independent of the legacy
synth. `python3 -B tools/physics/check_bow.py` qualifies synthetic mechanics.
`python3 -B tools/physics/render_bow_lab.py --output-dir /tmp/ph7-listening`
produces mechanical observation WAVs; not a validated violin preset.

### PH8 — Measurement & Identification Laboratory

See [measurement/identification](docs/physics/measurement-identification.md) and
[measurement plan](docs/physics/experiments/ph08-measurement-plan.md). Offline
standard-library Python: calibrated periodic force/velocity FRFs, complex weighted
fit, identifiability and frozen holdout; conditional contact-law comparison,
bow trace and raw WAV diagnostics. No new Rust solver or measured instrument.
Run `python3 -B tools/physics/check_identification.py` (native bridge included).
Use `--oracle-self-test --keep-fixture /tmp/ph8-fixture` for synthetic data and
standalone lab examples.

### PH9-A — Spectral Trajectory Laboratory

Independent offline harmonic trajectory extraction, manipulation and native
Rust resynthesis, plus blind Transfer of Performance A/B/C/D/E experiment.
See [spectral trajectories and experiment workflow](docs/physics/spectral-trajectories.md)
and [PH8-R observations](docs/physics/experiments/ph08-r-observations.md).
Run `python3 -B tools/physics/check_spectral.py` for synthetic/native qualification.
No new audio-engine path or physical validation claim.

### PH9-B1 — Spectral Transfer Qualification

Offline donor reconstruction/identity/pitch/time/clock ablation and phrase
comparison. Built-in repeats, ≥4 s clip duration and ≥2 s active-material
proxy; active RMS matched within listening groups. No new solver or generator.
See [transfer qualification](docs/physics/transfer-qualification.md).
Run `python3 -B tools/physics/check_transfer_qualification.py` for qualification.

## Native MCORE Desktop (Batch I)

```sh
cargo run --locked -p mcore-desktop -- examples/language-modules
```

Native Linux musical code IDE, not the legacy browser editor. For setup, session semantics, qualification and current limitations see [Desktop Batch I](docs/desktop-batch-i.md). Playback/transport belongs to Batch II.

### Desktop workstation (Batch II)

`cargo run --locked -p mcore-desktop -- examples/language-modules` opens the native editor with Transport, Timeline, Piano Roll and Mixer panels. Playback uses the existing native backends; explicit Apply and Seek reset DSP history. See [Desktop Batch II](docs/desktop-batch-ii.md) for workflow, limits and qualification.
