# Plugin hosting — U12

## Граница процесса

MCORE не загружает сторонний ABI в процесс редактора, scheduler или audio
callback. `plugins.mcore` компилируется в `PreparedPluginGraph`, который входит
в неизменяемый `ExecutionSnapshot`. Каждый исполняемый CLAP-узел получает
отдельный дочерний `mcore-plugin-host`.

Основной процесс содержит только безопасный Rust:

- заранее выделенные stereo-блоки;
- две bounded SPSC-очереди `rtrb` на узел;
- числовые `generation`, `sequence`, `frames`, `status`;
- отсутствие файлового I/O, ожидания процесса, mutex и выделений в callback.

`mcore-plugin-host` является единственной ABI-зоной с `unsafe`. Он открывает
`clap_entry`, выбирает plugin ID, выполняет init/activate/start/process и
закрывает экземпляр в обратном порядке. Плагин не получает указатель на
`ProjectDocument`, scheduler или mixer.

Исполняемый host должен находиться рядом с `mcore`/`mcore-cli` либо быть явно
задан через `MCORE_PLUGIN_HOST`. Для локальной проверки оба бинарника собираются
одной командой:

```bash
cargo build -p mcore-cli -p mcore-plugin-host
```

Пакетирование MCORE обязано устанавливать host вместе с основным бинарником;
иначе CLAP-узлы предсказуемо перейдут в fail-open bypass.

## Project-local manifest

Необязательный файл `plugins.mcore` задаёт линейную post-master цепь:

```text
plugin prism clap "plugins/prism.clap" "org.example.prism"
plugin legacy lv2 "plugins/legacy.so" "urn:example:legacy" precision=midi1
```

Формат строки:

```text
plugin NAME FORMAT "PROJECT_RELATIVE_PATH" "PLUGIN_ID" [precision=MODE]
```

Поддержанные adapter kinds: `clap`, `lv2`, `vst3`. U12 исполняет CLAP; LV2 и
VST3 уже имеют стабильное место в manifest/snapshot, но до реализации их
адаптеров работают как fail-open bypass.

Путь обязан быть относительным, не может содержать `.`/`..`, root или platform
prefix. Символические и внешние пути не формируются manifest-ом.

## Fail-open

Отсутствующий бинарник, ошибка загрузки, неизвестный plugin ID, protocol error,
зависание или аварийное завершение child-процесса не отменяют загрузку проекта.
Realtime-узел остаётся в prepared graph и переходит в dry bypass с той же
блоковой задержкой, что и sandboxed обработка. Offline renderer ждёт ответ
текущего sequence вне callback не более пяти секунд; после timeout узел
отключается до конца сессии и работает как обычный dry bypass.

Каждый `ProcessReport` и итоговые realtime/headless/WAV отчёты содержат:

- `plugin_processed_nodes`;
- `plugin_bypassed_nodes`;
- `plugin_failed_nodes`.

Это счётчики вызовов узлов, а не уникальных экземпляров. Один блок с двумя
узлами может увеличить несколько счётчиков на два.

## Временная модель

Realtime sandbox boundary использует один block pipeline. Callback отправляет
текущий блок worker-потоку и читает ответ предыдущего sequence. Если ответ ещё
не готов, выводится предыдущий dry-блок. Это не превращает deadline miss в
блокировку звукового потока.

Realtime и offline используют один `ExecutionSnapshot`, один
`PreparedPluginGraph` и один `SineEngine::process_block`. Различается только
политика ожидания process bridge: realtime никогда не ждёт, offline может ждать
текущий ответ в обычном render-потоке с ограниченным timeout. Отдельной
упрощённой модели плагинов нет.

## Точность нот

Manifest фиксирует event transport capability:

- `clap-note-expressions` — нативная CLAP-модель;
- `midi2` — расширенная MIDI-точность;
- `midi1` — явная потеря микротональной и sample-time точности;
- `none` — аудиоэффект без note transport.

На текущем U12-проходе host выполняет stereo audio effect без параметров, GUI,
note events и state persistence. Поле точности уже проходит в prepared graph,
а CLI печатает предупреждение для `midi1`/`none`, чтобы будущий адаптер не мог
скрыто округлить музыкальные данные.

## Hot reload

Ноты, mixer и automation могут заменяться существующим lock-free handoff.
Изменение plugin graph требует перезапуска realtime-сессии: создание процессов,
ABI init и allocation запрещены в callback. Live compiler отклоняет такую
правку и сохраняет активный snapshot.

## Проверка

```bash
cargo test -p mcore-plugin
python3 tools/check_plugin_hosting.py
cargo run -p mcore-cli -- check examples/plugin-fail-open
cargo run -p mcore-cli -- probe examples/plugin-fail-open
```

`mcore-reference-clap` — тестовый cdylib с коэффициентом `0.5`. Проверка
поднимает реальный child host, проводит reset/process/stop по бинарному
протоколу, проверяет активный CLAP через offline engine и отдельно подтверждает,
что отсутствующие плагины не ломают CLI.
