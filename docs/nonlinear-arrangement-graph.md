# Нелинейный граф аранжировки — U11

U11 добавляет в единый `ProjectDocument` конечный граф частей композиции.
Исходные дорожки остаются локальными паттернами от позиции `0`; граф выбирает,
какие дорожки звучат в каждом посещении секции и куда это посещение ставится в
общем sample-time.

## Язык

```text
arrangement form(clock: main, start: intro, default: full) {
    section intro(duration: 2, tracks: (intro))
    section drive(duration: 2, tracks: (drive))
    section sparse(duration: 2, tracks: (sparse))
    section ending(duration: 2, tracks: (ending))

    transition intro -> drive when full
    transition intro -> sparse when sparse
    transition drive -> drive repeat 1
    transition drive -> ending
    transition sparse -> ending
}
```

В v0 один проект содержит не больше одного `arrangement`. Заголовок задаёт
часы длительностей, начальную секцию и маршрут по умолчанию. Секция требует
положительную длительность в долях выбранных часов и непустой список дорожек.

Переходы проверяются в таком порядке:

1. переход `when ROUTE`, совпадающий с выбранным маршрутом;
2. self-переход `repeat N`, пока выполнено меньше `N` дополнительных повторов;
3. один безусловный переход;
4. завершение траектории, если перехода нет.

`repeat` разрешён только в собственную секцию и ограничен целым числом.
Остальные рёбра обязаны образовывать DAG. Проверка также запрещает неизвестные
секции/дорожки, дубли условий, несколько безусловных выходов и недостижимые
секции. Защитный предел подготовленного пути — 10 000 посещений и 1 000 000
нот.

## Выбор траектории

Маршрут выбирается до scheduling:

```bash
cargo run -p mcore-cli -- probe examples/nonlinear-pulse --route full
cargo run -p mcore-cli -- probe examples/nonlinear-pulse --route sparse
cargo run -p mcore-cli -- render examples/nonlinear-pulse \
  --route sparse --output /tmp/sparse.wav
```

`play`, `live`, `probe` и `render` принимают одинаковый `--route`. Без него
используется `default` графа. `live` сохраняет выбранное имя при каждой
фоновой пересборке; правка, удалившая маршрут, отклоняется как обычный
last-good reload.

Нормативный `full` разворачивается в `intro → drive → drive → ending`, 14 нот
и 192 000 frames при 48 kHz. `sparse` даёт `intro → sparse → ending`, 8 нот и
144 000 frames. Повторный запуск одной траектории имеет тот же checksum.

## Подготовленный снимок

Scheduler заранее строит `PreparedArrangement` — имя выбранного маршрута и
числовой список посещений `(section_id, visit_index, start_frame, end_frame)`.
Ноты выбранных дорожек сдвигаются на начало посещения и обрезаются на его
конце. После этого DSP видит обычный отсортированный `ScheduledNote`; строк,
условий и обхода графа в callback нет.

Automation v0 остаётся на общей временной шкале документа. Секционная
automation и runtime-условия требуют отдельного контракта и не добавлены
скрыто. Application API и Pattern Editor показывают граф как read-only часть
того же документа; отдельная копия модели в браузере не создаётся.
