# Захват внутренней шины и немедленный луп — U15

U15 записывает post-fader stereo сигнал master или выбранной внутренней шины в
заранее выделенную память. Сразу после последнего записанного sample этот же
буфер начинает циклически поступать в выбранную return-шину через обычный
микшер. Внешнего аудиовхода, микрофона и скрытой записи устройства нет.

## Команда

```bash
cargo run -p mcore-cli -- capture-loop examples/nonlinear-pulse \
  --route full \
  --bus music \
  --return-bus master \
  --clock main \
  --beats 4 \
  --output captured-loop.wav
```

`--beats` принимает положительное целое или точную дробь `N/D`. Длина один раз
переводится через выбранные часы в frames фактического backend. По умолчанию
source и return — `master`, длина — 4 доли, часы — часы arrangement либо первые
корневые часы. Enter останавливает transport.

`--output` необязателен и должен быть обычным project-relative `.wav` в уже
существующей папке. После остановки готовый RAM-буфер записывается как stereo
IEEE float32 classic RIFF/WAV через временный файл и atomic rename.
Существующий файл не меняется без `--force`.

## Real-time путь

До воспроизведения `CaptureProcessor` получает:

- числовой индекс source bus;
- числовой индекс return bus;
- точное число frames и sample rate;
- `Vec<SampleFrame>` окончательного размера.

Для каждого sample mixer сначала получает очередной frame готового лупа в
return bus, затем обрабатывает обычные голоса, gain/pan и sends. Post-fader
frame source bus копируется в capture buffer, пока буфер не заполнен. Начиная
со следующего sample чтение идёт по кругу. Callback не открывает файл, не
меняет размер `Vec`, не берёт lock и не создаёт строк.

После остановки `CapturedBus::into_prepared_asset` перемещает тот же буфер в
`PreparedAudioAsset`; повторного чтения WAV и resampling нет. Поэтому захват
можно немедленно подключить к существующему sampler-контракту. Экспорт WAV —
дополнительная операция обычного потока, а не источник live-loop.

Защитный предел первого среза — 10 000 000 stereo frames. Захват ограничивает
нечисловые samples до нуля, сообщает число записанных/возвращённых frames и
полных capture-loop циклов. Это простой overdub-free луп: после заполнения
буфер больше не перезаписывается. Punch-in, слои, time-stretch и внешний input
не входят в U15.
