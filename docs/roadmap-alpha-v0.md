# Roadmap MCORE — Alpha v0

MVP `0.1.0-mvp` закрывает первый roadmap U01–U16. Alpha v0 — следующая
продуктовая граница. Она набрана из исходного широкого опросника A–T, а не из
новой независимой системы требований.

## Исходная маска

```text
A: 1011101111
B: 1111111111
C: 11111111111111
D: 1111111111
E: 1111111111
F: 111111111111
G: 11111111???1
H: 111111111111
I: 111111111?11
J: 10101111111?
K: 111111111111
L: 11?1111?1111
M: 1111111110?1
N: 111111111111
O: 11111100?1
P: 011011111111
Q: 1111111111?
R: ?11?1?1111
S: 1111111111
T: 11111?1111
V01: 1
V02: 3
```

В Alpha v0 входят только близкие к уже реализованному ядру пункты со значением
`1`. `?` остаётся нерешённым, `0` не повышается до требования автоматически.
Пункты A03/A04/A05/A07/A08/A09/A10 трактуются как уже действующие продуктовые
ограничения: экспериментальная музыка, доступный обычный workflow, первичность
микротональности/полиритмии, headless engine и модульность. Они не образуют
отдельный технический этап.

## A0.1 — синхронные Timeline + Piano Roll + Pattern

Маска: `B01`, `B02`, `B03`, `B10`, `C08`.

Добавить Timeline и Piano Roll как проекции `mcore-application`, сохранив
существующий Pattern Editor. Ни один редактор не владеет отдельным списком
событий.

Критерий: перемещение одного materialized event в любом представлении сразу
видно в остальных и после save присутствует в исходном `.mcore`.

## A0.2 — tracker и нотная проекция

Маска: `B04`, `B05`, `B10`, `D09`.

Добавить tracker и обычную нотную запись как адаптеры единого документа.
Микротональная нотация не квантует underlying pitch model.

Критерий: один стабильный event ID редактируется из Pattern, Piano Roll,
tracker и notation view без преобразования формата проекта.

## A0.3 — нелинейный и генеративный composition graph

Маска: `B07`, `B08`, `G01`–`G08`; фундамент U11 уже существует.

Сделать arrangement graph редактируемым, добавить clip/scene projection,
варианты фрагментов, условные/вероятностные переходы, зависимости событий,
неразрушающие преобразования и генеративные области. `G08` реализовать как
retrospective capture музыкальных событий, не как обязательную запись аудио.

Критерий: graph/scene edits сохраняются в один проект, а выбранное исполнение
по-прежнему компилируется в конечный prepared route до audio callback.

## A0.4 — компонуемый язык и live-command surface

Маска: `C02`, `C03`, `C04`, `C06`, `C08`, `C09`, `C10`, `C14`.

Добавить reusable functions/macros/libraries, локальные live-команды и первый
scripting adapter вне realtime thread. Код адресует application/plugin
parameters через структурированные ID.

Критерий: reusable code, live commands и один script adapter проходят тот же
parser/compiler/snapshot pipeline, что обычный проект.

## A0.5 — расширенная микротональность

Маска: `D04`, `D07`, `D08`, `D09`, `D10`; фундамент `D01/D02/D03/D05/D06`
уже заложен MVP.

Добавить Scala `.scl`/`.kbm`, continuous pitch curves, harmony-dependent tuning,
метаданные микротональной нотации и tuning morph. MIDI note number не становится
источником истины для высоты.

Критерий: realtime/offline согласуются на проекте с glide и изменяемым строем,
а редакторы сохраняют исходную точность высоты.

## A0.6 — harmony geometry workspace

Маска: `E01`–`E10`.

Интерактивные круги, решётки и геометрические преобразования гармонии строятся
поверх multi-view application API. Это редакторы и анализаторы, а не картинки.

Критерий: геометрическое действие создаёт/изменяет явный музыкальный материал,
имеет undo и сохраняется в обычный проект.

## A0.7 — расширенное устройство времени

Маска: оставшиеся близкие `F01`–`F12`, включая `F12`, поверх уже реализованных
точных clocks/polyrhythm/polymeter/tuplets.

Добавить графическое редактирование нескольких временных масштабов и per-line
swing/humanize. При deterministic mode humanize имеет явный seed.

Критерий: multi-clock проект со swing/humanize детерминирован в probe/render и
редактируется без потери рационального source timing.

## A0.8 — sampler и конструктор инструментов

Маска: `H01`–`H12`; приоритет `H02`, `H11`, `H12`, поскольку базовые sampler и
synth уже существуют.

Добавить slicing, pitch/time transformations и instrument graph, объединяющий
samples, synthesis и code. Собранный инструмент сохраняется как переносимый
project-local module.

Критерий: один переносимый instrument module загружается без глобального state
и даёт согласованный realtime/offline результат.

## A0.9 — универсальная modulation/parameter graph

Маска: определённые `I01`–`I09`, `I11`, `I12`; `I10=?` не входит.

Расширить существующую адресацию gain/pan automation на числовые параметры
application, instruments и plugins. Callback использует только prepared numeric
addresses и bounded modulation graph.

Критерий: несколько источников модуляции управляют synth, mixer и plugin
parameters без строкового поиска, lock или allocation в callback.

## A0.10 — расширение plugin boundary

Маска: `J01` уже закрыт CLAP; `J03=1`, поэтому следующий native adapter — LV2.
`J02=0` (VST3) не является критерием Alpha v0.

LV2 реализуется через существующую isolated host-process boundary U12 и
подключается к A0.9. Ограниченные note interfaces сохраняют diagnostics о
потере pitch/timing precision.

Критерий: reference CLAP и LV2 проходят process isolation, fail-open и
no-callback-blocking проверки.

## A0.11 — расширенная визуализация и анализ

Маска: `K01`–`K12`. U13 закрывает базовое редактируемое 3D-ядро K01/K03/K04 и
часть K02: mapping axes/color/size. Остальные свойства K02 и K05–K12 переходят
сюда.

Добавить spectrum/oscilloscope/phase/loudness views, геометрию harmony/rhythm и
расширяемый visualizer boundary. Визуализация читает transport/snapshot data,
а музыку меняет только application commands.

Критерий: analysis/visual views используют те же ID и transport state и не
создают параллельную модель score.

## Alpha v0 release gate

Alpha v0 считается реализованной только после A0.1–A0.11 и общего gate:

- все graphical views редактируют один документ и разделяют stable IDs;
- code/GUI round-trip не материализует процедурную музыку неявно;
- microtonal и multi-clock semantics переживают каждый editor;
- realtime callback остаётся allocation/I/O/lock-free по контракту;
- realtime/offline используют общие DSP/plugin/spatial paths;
- CLAP и LV2 fail-open через isolated process boundary;
- project-local modules/configuration переживают save/reload;
- `cargo fmt`, `cargo check`, `cargo test` и integration checks проходят;
- только после этого версия меняется с `0.1.0-mvp` на `0.2.0-alpha.0`.

Остальные выбранные пункты исходной маски не удаляются: они остаются
кандидатами следующих alpha-итераций, но не являются gate для Alpha v0.
