# L7 — transport-relative spatial motion

`spatial.mcore` remains the spatial scene authority. Extend a source with
`distance=M` (default 1 m), and add `motion NAME SECONDS AZIMUTH ELEVATION DISTANCE`
lines after its declaration. See `examples/language-motion`.

A source declaration supplies the pose at t=0; subsequent motion times are
strictly increasing seconds (max 86400). At most 64 poses including t=0 per
source. Azimuth follows shortest arc (180-degree tie moves negative), elevation
and distance interpolate linearly. Angles are degrees; distances 1..1000 m.
Gain is scaled by 1/distance. Last pose holds. This applies to all existing
FOA decoders, including stereo and the approximate binaural matrix.

Runtime evaluates absolute sample time, not block time. No allocation or mutable
trajectory history in decoding; static scenes retain original coefficients.
Existing spatial scene changes still require restart during live playback.
This is not physical propagation: no Doppler, HRTF, occlusion or room geometry.
Use existing aux/reverb buses as separately placed reflection sources.
