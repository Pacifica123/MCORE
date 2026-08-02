# Sampler и аудиоассеты

U08 добавляет импорт готового звука без внешнего аудиовхода. WAV принадлежит
проекту, подготавливается до запуска DSP и проходит существующий граф шин.

## Объявление

```text
audio glass_hit = wav("assets/glass-hit.wav")
instrument glass_sampler = builtin.sampler(asset: glass_hit)

track sampled-glass(
    clock: main,
    tuning: nineteen,
    instrument: glass_sampler,
) -> glass {
    play note(0, duration: 1/2)
}
```

ID ассета становится `asset:glass_hit`, инструмента —
`instrument:glass_sampler`. Domain хранит относительный путь и явную ссылку
инструмента на ассет; абсолютный путь в документ не попадает.

## Безопасный каталог

`mcore-assets` принимает только путь, состоящий из обычных относительных
компонентов. Запрещены:

- абсолютные пути;
- `.` и `..`;
- не-WAV расширения;
- каталог вместо файла;
- symbolic link в позиции файла;
- canonical path вне корня проекта;
- файл больше 512 MiB;
- больше 4096 ассетов или 100000000 подготовленных frames на ассет.

`mcore check` открывает каталог и проверяет WAV. Поэтому отсутствующий или
сломанный ассет обнаруживается до воспроизведения.

## WAV v0

Поддержаны classic RIFF/WAVE:

- mono или stereo;
- PCM16 (`format 1`);
- IEEE float32 (`format 3`);
- положительный sample rate;
- корректный block align и целое число frames.

Float sample обязан быть конечным и находиться в защитном диапазоне
`-16..16`. Неизвестные RIFF chunks пропускаются. Decoder читает frames через
`BufReader`; полный файл сначала в один byte-буфер не загружается.

## Подготовка sample rate

После decoding обычный поток переводит asset в stereo и sample rate будущего
`ExecutionSnapshot`. Первый алгоритм — детерминированная линейная
интерполяция. Она выполняется целиком до передачи снимка звуковому потоку.

В snapshot лежат:

- `Arc<[SampleFrame]>` каждого подготовленного ассета;
- числовой индекс ассета у sampler-ноты;
- source sample rate и checksum для диагностики.

Callback не открывает WAV, не ищет asset по строке и не меняет sample rate.
При hot reload новый банк готовится worker'ом, а старый освобождается вместе со
старым snapshot вне callback.

## Первый sampler

`builtin.sampler` — one-shot голос:

- начинает asset с первого frame на границе события;
- использует velocity и pan ноты;
- идёт во входную шину дорожки;
- завершается на конце asset или на конце ноты;
- при loop снова использует уже подготовленный buffer;
- участвует в том же voice limit и детерминированном voice stealing.

Степень ноты пока не меняет скорость или высоту sample. Это явно ограниченный
первый sampler, а не скрытый плохой pitch shifter. Root key, loop points,
envelope, slicing и качественные режимы resampling остаются следующими
расширениями U08.

## Общий DSP-путь

В engine один голос выбирает источник `Sine` либо `Sample`, а дальше оба дают
stereo frame в один `mcore-mixer`. Поэтому sampler автоматически получает:

- channel/group/aux/master routing;
- sends и задержанный feedback;
- gain/pan automation;
- PipeWire, JACK, headless и hot reload;
- offline float32/pcm16 WAV.

Нормативный `glass-hit.wav` хранится при 24 kHz, готовится в 6000 stereo
frames при 48 kHz и запускается семь раз. Итоговый `first-pulse` содержит 35
нот, но сохраняет прежний конец timeline `302000`.
