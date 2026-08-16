# Архитектура MCORE

## Главная граница

Музыкальный смысл и реальное воспроизведение разделены.

```mermaid
flowchart TD
    A["Файлы проекта"] --> B["Парсер и компилятор"]
    B --> C["Единый музыкальный документ"]
    I["Pattern Editor"] --> J["Application API"]
    V["Editable 3D view"] --> J
    W["view3d.mcore"] --> V
    J --> B
    K["WAV-ассеты"] --> L["Подготовленный каталог"]
    C --> D["Планировщик"]
    L --> D
    P["plugins.mcore"] --> Q["Prepared plugin graph"]
    Q --> D
    S["spatial.mcore"] --> T["Prepared spatial scene"]
    T --> D
    D --> E["Неизменяемый снимок исполнения"]
    E --> F["Общий synth / sampler / mixer / spatial DSP"]
    M["Arrangement route"] --> D
    F --> N["RAM bus capture / loop"]
    N --> F
    F --> R["Изолированные CLAP host-процессы"]
    R --> U["FOA encode + explicit decoder"]
    U --> G["PipeWire / JACK"]
    U --> H["Offline WAV"]
```

Всё до снимка исполнения работает в обычных потоках и может выделять память,
читать файлы и строить подробные диагностики. Звуковой поток получает только
заранее подготовленные данные.

## Слои

### 1. Domain

`mcore-domain` описывает:

- точное время и его исходную единицу;
- часы, их темп, размер, относительную скорость и фазу;
- строи, интервалы и высоты;
- стабильные ID;
- ноты, дорожки, инструменты, шины, посылы, automation lanes и конечный
  arrangement graph;
- структурную проверку документа.

Domain не знает о файлах, TOML, PipeWire, JACK, окнах и командах терминала.

### 2. Project и Language

`mcore-project` и `mcore-language` отвечают за:

- чтение папки проекта;
- разбор `mcore.toml` и `.mcore`;
- сохранение комментариев и исходного оформления через конкретное
  синтаксическое дерево;
- диагностику с путём, строкой и столбцом;
- атомарную сборку новой версии документа;
- стабильное сопоставление исходного фрагмента и ID сущности.

Ошибка нового текста не уничтожает последнюю исправную версию.

`mcore-language` не открывает файлы. Он получает путь и текст, строит CST,
проверяет ограниченную грамматику v0 и компилирует её в domain. `mcore-project`
владеет `mcore.toml`, проверкой относительного entry-пути, чтением UTF-8 и
polling-watcher. Поэтому парсер можно использовать отдельно, а файловый слой
невозможно случайно протащить в domain.

### 3. Application и Editor

`mcore-application` является единственной границей структурированного
редактирования. Он принимает команды с revision guard, изменяет CST вместе с
`ProjectDocument`, хранит undo/redo и публикует файл атомарно. Материализация
разворачивает вычисленную дорожку в новый независимый блок явных событий;
исходный генератор при этом не переписывается.

`mcore-editor` — первый клиент этого API. Локальные Pattern Editor и editable
3D view показывают процедурный результат read-only, разрешают materialize и
затем прямое изменение
или удаление явных событий. HTTP-shell слушает только loopback; браузер не
получает отдельную модель композиции и не пишет `.mcore` самостоятельно.

### 4. Assets, Compiler и Scheduler

`mcore-assets` проверяет project-local пути, последовательно декодирует mono или
stereo WAV PCM16/float32 и заранее переводит звук в stereo/sample rate будущего
снимка. Файлы, декодирование и resampling никогда не входят в callback.

Компилятор разворачивает декларации и функциональные преобразования в
неизменяемый снимок:

- разрешает ссылки;
- проверяет циклы и диапазоны;
- переводит точные музыкальные позиции в расписание;
- разрешает выбранный route в конечный список посещений секций;
- сохраняет точные сетки долей и циклов для hot reload;
- готовит непрерывные буферы параметров без поиска по строкам во время callback.

`mcore-scheduler` переводит дробное время в номера сэмплов только для
конкретного темпа и sample rate. Он строит неизменяемый `ExecutionSnapshot`,
разрешает частоты, строит порядок шин, назначает числовые адреса gain/pan,
переводит automation и задержки в sample-time, заранее вычисляет приращение
фазы/stereo-gain и разрешает spatial source buses. `PreparedSpatialScene`
содержит только numeric bus indices, FOA coefficients и фиксированный decoder.
Исходные дроби в документе не заменяются округлёнными значениями.

Если документ содержит arrangement graph, scheduler проверяет его до DSP,
выбирает `--route`, вычисляет границы каждого посещения секции и
сдвигает/обрезает локальные ноты. `ExecutionSnapshot` хранит только конечный
`PreparedArrangement` и уже отсортированные ноты; runtime-условий в нём нет.

Производные часы используют отображение:

```text
parent_beat = phase + local_beat / rate
```

Поэтому `rate(5/7)` укладывает пять локальных долей в семь родительских.
`phase` задаётся в долях непосредственного родителя. Для цепочки часов
планировщик заранее сворачивает scale и offset до корневых часов.

Позиция начала и позиция конца каждой ноты переводятся из точных значений
независимо и округляются к ближайшему сэмплу, половины — от нуля. Движок не
получает цепочку уже округлённых длительностей, поэтому ошибка не накапливается.

### 5. Engine

`mcore-engine` уже владеет:

- полифоническими голосами;
- встроенными sine- и one-shot sampler-голосами;
- предвыделенным пулом голосов;
- детерминированным voice stealing;
- обработкой заранее выделенных stereo source и interleaved output buffers;
- headless backend, который прогоняет те же DSP-блоки без аудиоустройства.

`mcore-mixer` исполняет подготовленный граф:

- принимает синтезированный stereo-сигнал в числовой индекс шины;
- складывает несколько automation lanes в один числовой параметр;
- применяет gain и stereo-balance pan;
- распространяет основные выходы и посылы в топологическом порядке;
- читает и пишет заранее выделенные кольца задержанных маршрутов;
- ограничивает нефинитный или опасно большой feedback и увеличивает только
  числовой счётчик.

Пути вида `bus:music.gain`, проверка циклов, перевод точных точек в frames и
размеры delay-колец принадлежат scheduler. В звуковом пути остаются только
индексы, срезы и числа.

`mcore-audio` добавляет transport Play/Stop поверх движка. Режим `Once`
заканчивается на последнем frame снимка и заполняет остаток последнего блока
нулём. Режим `Loop` сбрасывает готовый движок на frame `0`, не перечитывая
проект и не перестраивая snapshot.

При loop-сбросе mixer логически очищает feedback delay поколением, сбрасывает
automation cursors и начинает тот же снимок с frame `0` без очистки большого
буфера в callback. При hot reload он переносит новый snapshot, сбрасывает
голоса, delay-поколение и cursors, а затем восстанавливает ноты и вычисляет
automation по текущему transport frame. Размеры всех runtime-буферов остаются
неизменными.

Он не открывает файлы и не разбирает код.

Sampler-голос получает только числовой индекс подготовленного stereo-буфера.
Первый вариант играет ассет на естественной скорости и ограничивает его gate
ноты; pitch shifting и loop points остаются отдельным расширением.

`mcore-capture` является allocation-stable адаптером внутри DSP-контура. Он
заранее выделяет capture buffer, получает post-fader tap из `mcore-mixer` и
после заполнения подаёт очередной frame в числовой индекс return bus. После
остановки backend возвращает владение буфером обычному потоку: там он может
быть перемещён в sampler asset и независимо записан как WAV.

`mcore-plugin` готовит project-local `plugins.mcore` и исполняет линейную
post-master цепь через заранее выделенные stereo-блоки и bounded SPSC-очереди.
Основной процесс не загружает сторонний ABI. Каждый CLAP-узел принадлежит
отдельному `mcore-plugin-host`; missing, late или crashed узел остаётся в
снимке и даёт block-delayed dry bypass в realtime. Offline renderer ждёт ответ
вне callback с ограниченным timeout. LV2/VST3 используют ту же adapter границу,
но в текущем U12 ещё не исполняются.

`mcore-spatial` загружает необязательный `spatial.mcore`. Scheduler разрешает
post-fader source buses и заранее вычисляет first-order Ambisonics coefficients
в AmbiX ACN/SN3D. Engine копирует выбранные bus taps в предвыделенные blocks,
кодирует FOA и применяет фиксированную stereo, binaural, FOA либо 5.1 matrix.
Проект без manifest использует exact post-master stereo passthrough. Изменение
scene в live требует restart, потому что число sources/output channels входит в
геометрию заранее выделенных буферов.

### 6. Live

`mcore-live` соединяет watcher с transport, не меняя направление зависимостей:

1. worker читает изменившиеся файлы;
2. parser/compiler строят новый `ProjectDocument`;
3. scheduler строит полный `ExecutionSnapshot` под фактический sample rate;
4. worker кладёт снимок в заранее созданную SPSC-очередь ёмкостью один;
5. renderer принимает его на выбранной sample-границе;
6. старый снимок возвращается второй SPSC-очередью и уничтожается worker’ом.

Обе очереди создаются до воспроизведения. Их операции lock-free и wait-free.
Звуковой путь не выделяет память, не берёт блокировку и не уменьшает счётчик
последней ссылки на старый снимок.

Одновременно в звуковом пути находится не больше одной версии. Worker может
держать ещё одну ожидающую версию; более новая исправная правка заменяет её до
публикации. Ошибочная правка создаёт только обычную диагностику и не меняет
активный или уже ожидающий исправный снимок.

Граница задаётся при запуске:

- следующий блок;
- следующая доля выбранных часов;
- следующий такт выбранных часов;
- следующий цикл явно выбранных часов.

Если граница попала внутрь backend-блока, renderer делит готовые slices и
меняет snapshot ровно на её sample frame. Разбор текста и вычисление
музыкального расписания при этом уже закончены.

### 7. Backends

PipeWire и JACK реализуют общий `OutputBackend`. Выбор backend не меняет
музыкальный документ или DSP.

Основной PipeWire-путь запускает официальный `pw-cat` в режиме raw interleaved
`f32`. MCORE заранее выделяет 2/4/6-channel buffer и задаёт channel map для
stereo, FOA auxiliary channels либо 5.1. Поэтому сборка основного пути не
требует заголовков PipeWire или Rust FFI.

Необязательная feature `jack-backend` добавляет прямой stereo JACK process
callback. Она подходит как для JACK2, так и для PipeWire JACK-совместимости.
Sample rate и block size принадлежат JACK-серверу; 4/6-channel spatial decoder
пока отклоняется до callback.

Оба backend возвращают одну форму числового отчёта и, если был включён U15,
готовый `CapturedBus`. Строки ошибок, sampler-материализация, WAV и печать
формируются после callback.

### 8. Offline render

`mcore-render` является обычным клиентом готового `ExecutionSnapshot` и общего
synth/sampler engine. Он выполняет DSP в вызывающем потоке, получает
interleaved 2/4/6-channel output и потоково пишет WAV. Поэтому файловые операции
экспорта не попадают в JACK callback и не требуют отдельной музыкальной модели.

Рендер сначала пишет временный файл в каталоге результата. Итоговое имя
появляется только после успешной записи и `sync_all`. Размер classic RIFF/WAV
проверяется до синтеза, а весь звук никогда не накапливается в одном `Vec`.

### 9. UI

CLI, локальный Pattern Editor, будущие полные Timeline/Piano Roll и headless
render являются клиентами ядра. Ни один UI не становится владельцем композиции.

## Направление зависимостей

```text
mcore-cli -> project/language -> domain
mcore-editor -> application -> project/language -> domain
mcore-application -> project/language -> domain
mcore-cli -> headless-backend -> engine -> spatial/plugin/mixer/scheduler -> domain
mcore-cli -> audio -> engine -> spatial/plugin/mixer/scheduler -> domain
mcore-cli -> audio -> engine -> capture/assets/domain
mcore-cli -> live -> project/assets/audio/scheduler -> domain
mcore-cli -> render -> assets/engine/scheduler -> domain
mcore-scheduler -> spatial/plugin/assets/domain
mcore-plugin-host -> plugin
```

Обратные зависимости запрещены: `domain` не импортирует engine, а engine не
импортирует GUI.

## Инварианты

1. Время в документе не хранится как фиксированный PPQ.
2. Высота в документе не хранится только как MIDI note number.
3. Все адресуемые сущности имеют стабильный ID.
4. Случайный процесс получает сохранённый seed.
5. Новый снимок либо целиком принят, либо целиком отвергнут.
6. Звуковой callback не ждёт компилятор, файловый watcher или UI.
7. Сломанный внешний модуль изолируется отдельным процессом.
8. Отсутствующий модуль не мешает открыть и исследовать остальной проект.

## Текущие crate

- `mcore-domain` — музыкальные сущности и инварианты;
- `mcore-application` — структурированные команды, revision guard, undo/redo,
  materialize и атомарное source-preserving сохранение;
- `mcore-assets` — безопасный WAV-каталог, decoder и подготовка sample rate;
- `mcore-capture` — preallocated post-fader bus capture, RAM-loop и
  off-callback sampler/WAV materialization;
- `mcore-language` — токены, CST, parser, diagnostics и compiler;
- `mcore-project` — manifest, безопасная загрузка и last-valid watcher;
- `mcore-editor` — локальный HTTP-shell, Pattern Editor и editable 3D view;
- `mcore-view3d` — project-local mapping осей/размера/цвета без копии score;
- `mcore-scheduler` — clock map, sample schedule, tuning resolution и
  неизменяемый execution snapshot, числовые параметры и подготовленный граф;
- `mcore-mixer` — предвыделенные шины, маршруты, automation и feedback delay;
- `mcore-plugin` — prepared plugin graph, bounded process bridge и fail-open
  runtime без стороннего ABI в основном процессе;
- `mcore-plugin-host` — единственная CLAP ABI/unsafe-зона;
- `mcore-reference-clap` — детерминированный тестовый CLAP effect;
- `mcore-spatial` — spatial manifest, prepared FOA encoder и decoder matrices;
- `mcore-engine` — предвыделенные sine/sampler-голоса, mixer runtime и headless
  backend;
- `mcore-audio` — transport, общий output trait, PipeWire/JACK и атомарные
  realtime-счётчики, а также SPSC-обмен снимками;
- `mcore-live` — worker компиляции, политика границы и last-good поведение;
- `mcore-render` — потоковый атомарный WAV `float32`/`pcm16` и числовой
  render-report;
- `mcore-cli` — команды `contracts`, `check`, `capture-loop`, `editor`, `live`,
  `play`, `probe`, `render` и `watch`.
