# Музыкальный язык MCORE v0

Версия v0 — небольшой детерминированный язык, достаточный для сборки первого
`ProjectDocument`. Она не пытается заранее стать универсальным языком
программирования.

## Полный пример

```text
audio glass_hit = wav("assets/glass-hit.wav")

tuning nineteen = edo(19, period: 2/1, reference: 440 Hz)

clock main = tempo(120 bpm) * meter(7/8)
clock five = main.rate(5/7).phase(1/3)

instrument pulse = builtin.sine()
instrument sampled = builtin.sampler(asset: glass_hit)

bus master = master(gain: 3/4, pan: 0)
bus music = group(output: master, gain: 4/5, pan: 0)
bus glass = channel(output: music, gain: 4/5, pan: -1/5)
bus shimmer = aux(output: master, gain: 1/4, pan: 1/3)

send glass-space = glass -> shimmer(gain: 1/4)
send shimmer-return = shimmer -> music(gain: 1/8, delay: 1 block)

automation breathe(target: music.gain, clock: main, depth: 1/10) {
    point(0, -1)
    point(7/2, 1)
    point(7, -1)
}

track glass(clock: five, tuning: nineteen, instrument: pulse) -> glass {
    let cell = seq(
        note(0, duration: 1/5),
        rest(duration: 1/5),
        note(11, duration: 2/5, velocity: 4/5, pan: -1/2),
    )

    play cell.repeat(7).stretch(5/4)
}
```

Комментарии начинаются с `//`. Пробелы, переводы строк и комментарии остаются
токенами CST, поэтому `reconstructed_source()` возвращает исходный текст без
переформатирования.

## Грамматика

Запись ниже описательная: `name` — ASCII-имя, `integer` — целое `i64`,
`positive-integer` — положительное целое, `rational` — `integer` либо
`integer/positive-integer`, `string` — строка в двойных кавычках с escapes
`\\`, `\"`, `\n` и `\t`.

```text
document        = declaration*
declaration     = audio | tuning | clock | instrument | bus | send | automation
                  | track | arrangement

audio           = "audio" name "=" "wav" "(" string ")"

tuning          = "tuning" name "=" "edo" "(" positive-integer ","
                  "period" ":" rational ","
                  "reference" ":" rational "Hz" ")"

clock           = root-clock | derived-clock
root-clock      = "clock" name "=" "tempo" "(" rational "bpm" ")"
                  "*" "meter" "(" positive-integer "/" positive-integer ")"
derived-clock   = "clock" name "=" name ".rate" "(" rational ")"
                  [ ".phase" "(" rational ")" ]

instrument      = "instrument" name "=" ( "builtin.sine" "(" ")"
                  | "builtin.sampler" "(" "asset" ":" name ["," "root_hz" ":" positive-integer] ")"
                  | "builtin.synth" "(" [name ":" integer ("," name ":" integer)* [","]] ")" )

bus             = "bus" name "=" bus-kind "(" [ bus-field
                  ("," bus-field)* [","] ] ")"
bus-kind        = "master" | "channel" | "group" | "aux"
bus-field       = "output" ":" name | "gain" ":" rational
                  | "pan" ":" rational

send            = "send" name "=" name "->" name "(" send-field
                  ("," send-field)* [","] ")"
send-field      = "gain" ":" rational
                  | "delay" ":" rational ("beat" | "beats") "on" name
                  | "delay" ":" integer ("block" | "blocks")

automation      = "automation" name "(" automation-field
                  ("," automation-field)* [","] ")" "{"
                  point+ "}"
automation-field = "target" ":" name "." ("gain" | "pan")
                  | "clock" ":" name | "depth" ":" rational
point           = "point" "(" rational "," rational ")"

track           = "track" name "(" track-field ("," track-field)* [","] ")"
                  "->" name "{" statement* "}"
track-field     = ("clock" | "tuning" | "instrument") ":" name
statement       = "let" name "=" expression | "play" expression
                  | materialized-event
materialized-event = "event" name "at" rational "from" string
                  "=" note

expression      = primary transform*
primary         = name | note | rest | sequence | "(" expression ")"
note            = "note" "(" integer ","
                  "duration" ":" rational
                  ["," "velocity" ":" rational]
                  ["," "pan" ":" rational] [","] ")"
rest            = "rest" "(" "duration" ":" rational [","] ")"
sequence        = "seq" "(" [ expression ("," expression)* [","] ] ")"
transform       = ".repeat" "(" positive-integer ")"
                  | ".stretch" "(" rational ")"

arrangement     = "arrangement" name "(" arrangement-field
                  ("," arrangement-field)* [","] ")" "{"
                  arrangement-statement* "}"
arrangement-field = "clock" ":" name | "start" ":" name
                  | "default" ":" name
arrangement-statement = section | transition
section         = "section" name "(" "duration" ":" rational ","
                  "tracks" ":" "(" name ("," name)* [","] ")" ")"
transition      = "transition" name "->" name
                  [ "when" name | "repeat" positive-integer ]
```

Поля `clock`, `tuning`, `instrument`, а также `duration`, `velocity` и `pan`
разрешено переставлять. Повтор поля является ошибкой.

## Смысл конструкций

- Объявления получают стабильные namespaced ID: `clock:main`,
  `tuning:nineteen`, `asset:glass_hit`, `instrument:pulse`, `track:glass`.
- `audio name = wav("path")` добавляет project-local WAV в проверяемый каталог.
- `builtin.sampler(asset: name)` запускает подготовленный one-shot asset. Поле root_hz включает транспонирование по строю дорожки.
- `seq` соединяет элементы последовательно.
- `rest` двигает курсор, но не создаёт событие.
- Каждый следующий `play` начинается после длительности предыдущего `play`.
- `repeat(n)` создаёт `n` последовательных копий.
- `stretch(k)` умножает точные позиции и длительности на положительную дробь
  `k`.
- `note` использует строй дорожки; первый аргумент является целой ступенью, а не
  MIDI-номером.
- `velocity` по умолчанию равна `1`, `pan` — `0`.
- Производные часы наследуют tempo и meter родителя, сохраняя собственные
  точные `rate` и `phase`.
- `rate(5/7)` означает, что пять локальных долей занимают семь долей родителя.
- `phase(1/3)` означает, что нулевая локальная доля начинается на позиции
  `1/3` в долях родительских часов. В цепочке производных часов фазы
  последовательно переводятся в корневые доли.
- В документе должна быть ровно одна шина `master`; у неё нет `output`.
  `channel`, `group` и `aux` обязаны иметь основной выход.
- `gain` шины по умолчанию равен `1`, `pan` — `0`; глубина automation по
  умолчанию равна `1`.
- `send source -> destination` добавляет параллельный маршрут. Без `delay`
  он участвует в обычном ациклическом графе.
- `delay: N block` создаёт задержанный маршрут. Один block равен фактическому
  block size выбранного backend или headless-пробы. `N` должен помещаться в
  `u32`; ноль эквивалентен мгновенному маршруту.
- `automation` адресует только `gain` либо `pan`. Позиции точны в долях
  выбранных часов, значения и `depth` находятся в диапазоне `-1..1`.
- Между соседними точками значение интерполируется линейно; до первой и после
  последней точки удерживается крайнее значение.
- Несколько lanes одного параметра складываются с его базовым значением:
  `base + Σ(value × depth)`, затем gain ограничивается `0..1`, pan —
  `-1..1`.
- Путь дорожки после `->` выбирает входную шину её синтезированного сигнала.
- `event name at position from "event:id" = note(...)` создаёт независимое
  адресуемое событие с точной позицией и историей происхождения. Оно не двигает
  последовательный курсор `play`.
- Один `arrangement` задаёт конечный граф секций. `clock` определяет единицу
  `duration`, `start` — первую секцию, `default` — маршрут без явного
  `--route`. Дорожки секции трактуются как локальные паттерны от позиции `0`.
- `when route` выбирается до scheduling; `repeat N` разрешён только как
  ограниченный self-переход; переход без суффикса является fallback.
- Scheduler разворачивает траекторию в sample-time до callback. Ноты,
  начинающиеся за концом секции, исключаются, пересекающие конец — обрезаются.

Шины, посылы и lanes получают стабильные ID `bus:name`, `send:name` и
`automation:name`. Процедурные ноты получают детерминированные ID вида
`event:glass.00000`. Они устойчивы к изменениям пробелов и комментариев, но
считаются временными при структурной перестановке выражений. Явный statement
`event e00000 ...` получает стабильный ID вида
`event:glass-materialized-01.e00000` и потому доступен прямому графическому
редактированию.

## Ограничения v0

- `edo` пока принимает только период `2/1`, который представляется точными
  `1200/divisions` центами. Обобщённый EDO произвольного ratio-периода нельзя
  подменять округлённым float, поэтому для него потребуется отдельное domain-
  представление.
- Параметры builtin.synth, sampler и музыкальных задержек описаны в [справочнике](instrument-cookbook.md).
- Автоматизируются только параметры шин `gain` и `pan`.
- В снимке v0 допускается не больше 64 шин, 256 маршрутов, 256 automation
  lanes и суммарно 262144 frames задержки.
- Одна lane содержит не больше 100000 точек. После перевода в sample-time две
  её точки не могут попасть в один frame.
- Мгновенный граф маршрутов обязан быть ациклическим. Цикл разрешён только
  через явно задержанный send с gain меньше `1`.
- `repeat` конечен: `1..=10000`.
- Один arrangement содержит конечные секции и нециклические переходы, кроме
  bounded self-repeat. Подготовленный путь ограничен 10000 посещений и 1000000
  нот.
- Одна дорожка после разворачивания содержит не больше 100000 нот.
- Нет бесконечного языкового `loop`, функций пользователя, рекурсии,
  вычисляемых runtime-условий, случайности, include, Python или Lua. Метка
  `when route` — заранее выбранное имя траектории, а не выполняемый код.
- Язык не читает произвольные файлы, не обращается к сети и не запускает
  команды.

Эти ограничения дают конечную атомарную сборку документа. Модель бесконечного
воспроизведения принадлежит scheduler/engine, а не parser.

## Ошибки и внешний редактор

Диагностика содержит:

- код;
- путь;
- исходный диапазон в байтах;
- строку и столбец;
- строку исходника с подчёркиванием.

`mcore check <project>` выполняет одну сборку. `mcore watch <project>` проверяет
изменения файлов с заданным интервалом. Исправная версия атомарно заменяет
`last_good`; ошибочная версия выдаёт диагностику, но не уничтожает предыдущий
документ.

`mcore live <project>` использует тот же watcher, затем отдельно строит
`ExecutionSnapshot` для фактического sample rate. Только исправный и полностью
запланированный снимок передаётся звуковому движку на выбранной границе.
Ошибочный текст не меняет активный звук.
