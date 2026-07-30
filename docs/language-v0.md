# Музыкальный язык MCORE v0

Версия v0 — небольшой детерминированный язык, достаточный для сборки первого
`ProjectDocument`. Она не пытается заранее стать универсальным языком
программирования.

## Полный пример

```text
tuning nineteen = edo(19, period: 2/1, reference: 440 Hz)

clock main = tempo(120 bpm) * meter(7/8)
clock five = main.rate(5/7).phase(1/3)

instrument pulse = builtin.sine()

track glass(clock: five, tuning: nineteen, instrument: pulse) -> master {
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
`integer/positive-integer`.

```text
document        = declaration*
declaration     = tuning | clock | instrument | track

tuning          = "tuning" name "=" "edo" "(" positive-integer ","
                  "period" ":" rational ","
                  "reference" ":" rational "Hz" ")"

clock           = root-clock | derived-clock
root-clock      = "clock" name "=" "tempo" "(" rational "bpm" ")"
                  "*" "meter" "(" positive-integer "/" positive-integer ")"
derived-clock   = "clock" name "=" name ".rate" "(" rational ")"
                  [ ".phase" "(" rational ")" ]

instrument      = "instrument" name "=" "builtin.sine" "(" ")"

track           = "track" name "(" track-field ("," track-field)* [","] ")"
                  "->" name "{" statement* "}"
track-field     = ("clock" | "tuning" | "instrument") ":" name
statement       = "let" name "=" expression | "play" expression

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
```

Поля `clock`, `tuning`, `instrument`, а также `duration`, `velocity` и `pan`
разрешено переставлять. Повтор поля является ошибкой.

## Смысл конструкций

- Объявления получают стабильные namespaced ID: `clock:main`,
  `tuning:nineteen`, `instrument:pulse`, `track:glass`.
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

Локальные ноты получают детерминированные ID вида `event:glass.00000`. Они
устойчивы к изменениям пробелов и комментариев, но считаются временными при
структурной перестановке выражений. Явные адресуемые ID нот появятся до первой
автоматизации; текущий формат уже требует явный ID для любой сущности, на
которую должна ссылаться другая часть проекта.

## Ограничения v0

- `edo` пока принимает только период `2/1`, который представляется точными
  `1200/divisions` центами. Обобщённый EDO произвольного ratio-периода нельзя
  подменять округлённым float, поэтому для него потребуется отдельное domain-
  представление.
- Есть только `builtin.sine()` без параметров и неявная шина `master`.
- `repeat` конечен: `1..=10000`.
- Одна дорожка после разворачивания содержит не больше 100000 нот.
- Нет бесконечного `loop`, функций пользователя, рекурсии, условий, случайности,
  include, Python или Lua.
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
