# First Pulse

Это нормативный исполняемый пример гибридного языка MCORE v0.

Он фиксирует выбранное направление синтаксиса:

- декларации проекта читаются сверху вниз;
- композиционные преобразования имеют функциональную форму;
- `1/5`, `5/7` и `2/1` остаются точными дробями;
- фаза `1/3` сдвигает дочерние часы в системе родителя;
- строй выбирается явно и не сводится к MIDI-номеру;
- дорожка входит в channel, затем проходит group и master;
- aux получает обычные посылы, а обратный маршрут имеет явную задержку;
- две независимые lanes модулируют один `music.gain`;
- идентификаторы, созданные парсером, должны оставаться стабильными между
  перезагрузками.

Проверка проекта:

```bash
cargo run -p mcore-cli -- check examples/first-pulse
cargo run -p mcore-cli -- probe examples/first-pulse
cargo run -p mcore-cli -- play examples/first-pulse
cargo run -p mcore-cli -- live examples/first-pulse
cargo run -p mcore-cli -- render examples/first-pulse \
  --output /tmp/first-pulse.wav
```

Парсер строит 19-EDO, две связанные системы часов, sine-инструмент, четыре
шины, три посыла, три automation lanes и дорожку с 28 нотами. Конечный
`.repeat(7)` выбран намеренно: бесконечные циклы принадлежат transport, а не
маскируются конечным `ProjectDocument`.

При `48000 Hz` headless-проба строит 28 событий в диапазоне
`8000..302000` сэмплов. Первая граница равна точному сдвигу `1/3` родительской
доли, а интервалы внутри паттерна сохраняют исходные пятые доли до последнего
этапа планирования.

При block size `256` feedback-посыл `shimmer-return` получает ровно `256`
frames задержки. `probe` также показывает восемь стабильных числовых
gain/pan-адресов. `breathe` и `flicker` складываются в адрес `music.gain`,
после чего итоговое значение ограничивается допустимым диапазоном.

Офлайн-рендер при той же геометрии создаёт ровно `302000` stereo frames, без
нулевого дополнения до следующего блока. `float32`-файл занимает `2416056`
байт и имеет checksum audio data `9e32b2345d6b981a` для текущего встроенного
DSP:

```bash
cargo run -p mcore-cli -- render examples/first-pulse \
  --output /tmp/first-pulse.wav \
  --format float32 \
  --sample-rate 48000 \
  --block-size 256 \
  --voices 64
```

Checksum фиксирует этот конкретный нормативный пример и должен обновляться
осознанно при изменении DSP.

Для непрерывного прослушивания:

```bash
cargo run -p mcore-cli -- play examples/first-pulse --loop
```

Каждый цикл снова начинает тот же заранее подготовленный snapshot с frame `0`;
feedback tail и automation cursors логически сбрасываются без выделения памяти.

Для изменения файла во время звучания:

```bash
cargo run -p mcore-cli -- live examples/first-pulse --apply bar
```

Измени `score/main.mcore` во внешнем редакторе. Исправная версия будет
подготовлена в фоне и применена на следующем такте `clock:main`; ошибка
останется только в диагностике, а предыдущий snapshot продолжит играть.

Для полиритмической границы дочерних часов:

```bash
cargo run -p mcore-cli -- live examples/first-pulse --apply cycle:five
```
