# MCORE

**Music Computational Orchestration and Rhythmic Engine** — Linux-first
музыкальная среда на Rust для микротональности, полиритмии, алгоритмической
композиции и других экспериментальных способов работы со звуком.

MCORE не строится как копия FL Studio. Основа проекта — единый музыкальный
документ, который можно будет редактировать кодом, графическими редакторами и
другими представлениями без появления нескольких расходящихся версий одной
композиции.

## Текущее состояние

Репозиторий завершил этап `realtime-audio-output`.

Уже есть:

- Cargo workspace из семи изолированных слоёв;
- точные сокращённые дроби для времени, темпа и интервалов;
- независимые музыкальные часы и связи между ними;
- высота как ступень строя, отношение/центы или частота, а не MIDI `0..127`;
- несколько строев внутри одного документа;
- стабильные читаемые ID;
- базовые сущности проекта: события, дорожки, инструменты и шины;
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
- атомарные счётчики блоков, frames, underrun, нот, циклов и voice stealing.

Пока нет применения изменений во время звучания и микшера. `mcore watch`
проверяет новый текст и хранит последний исправный документ, но активный
аудиоснимок не заменяет. Это граница следующего патча `hot-reload`.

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
```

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

Для работы через внешний редактор:

```bash
cargo run -p mcore-cli -- watch examples/first-pulse
```

Исправный файл заменяет последний документ целиком. Ошибочная версия показывает
диагностику и не уничтожает предыдущую. Watcher пока остаётся наблюдением за
проектом, а не звуковым hot reload.

Headless-проба запускает реальный scheduler и sine-DSP, но не создаёт WAV:

```bash
cargo run -p mcore-cli -- probe examples/first-pulse \
  --sample-rate 48000 --block-size 256 --voices 64
```

Команда показывает sample-границы, частоты, peak, RMS и checksum. Одинаковый
проект при одинаковых параметрах даёт одинаковую последовательность блоков.

## Структура

```text
crates/
  mcore-audio/     transport, PipeWire/JACK output и realtime-счётчики
  mcore-domain/    точная музыкальная модель, не зависящая от UI и аудио
  mcore-engine/    предвыделенные sine-голоса и headless DSP backend
  mcore-language/  CST, парсер и сборка музыкального документа
  mcore-project/   manifest, безопасная загрузка папки и watcher
  mcore-scheduler/ точное sample-расписание и execution snapshot
  mcore-cli/       консольная точка входа
docs/
  architecture.md
  language-v0.md
  language-direction.md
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
