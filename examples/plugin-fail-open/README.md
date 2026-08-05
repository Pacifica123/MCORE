# Plugin Fail-Open

Нормативный U12-пример намеренно ссылается на отсутствующие CLAP и LV2
библиотеки. Проект обязан пройти `check`, построить один и тот же prepared
plugin graph для `probe`, `render`, `play` и `live`, а оба узла — работать как
блоково-задержанный dry bypass с числовыми счётчиками отказа.

```bash
cargo run -p mcore-cli -- check examples/plugin-fail-open
cargo run -p mcore-cli -- probe examples/plugin-fail-open
```

LV2 и VST3 уже представлены стабильными adapter kinds в manifest/snapshot, но
U12 выполняет сторонний ABI только для CLAP. Их process adapters остаются
fail-open до отдельного расширения этой же границы.
