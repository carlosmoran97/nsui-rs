# Synthetic Vorbis fixtures

These short synthetic sounds were generated for decoder testing. No original
NSUI assets or commercial recordings are used. The `.ogg` files are committed so
the Rust tests do not need FFmpeg or an encoder installed.

The generation commands below require an FFmpeg build with `libvorbis`. They
were run once during development; they are not part of building or running NSUI.

```sh
ffmpeg -v error -f lavfi -i 'sine=frequency=440:sample_rate=22050:duration=0.15' -c:a libvorbis -q:a 3 sine-mono.ogg
ffmpeg -v error -f lavfi -i 'aevalsrc=0.12*sin(2*PI*440*t)|0.1*sin(2*PI*660*t):s=44100:d=0.15' -c:a libvorbis -q:a 5 sine-stereo.ogg
ffmpeg -v error -f lavfi -i 'aevalsrc=0.7*lt(mod(t\,0.04)\,0.002)+0.2*sin(2*PI*440*t)|0.6*lt(mod(t\,0.065)\,0.003)-0.2*sin(2*PI*880*t):s=48000:d=0.25' -c:a libvorbis -q:a 0 transient-stereo.ogg
ffmpeg -v error -f lavfi -i 'aevalsrc=1.8*sin(2*PI*800*t):s=96000:d=0.12' -c:a libvorbis -q:a 10 clipped-mono.ogg
ffmpeg -v error -f lavfi -i 'anoisesrc=color=white:sample_rate=32000:duration=1.25:amplitude=0.25:seed=1' -ac 2 -c:a libvorbis -q:a 6 noise-stereo.ogg
```

The ignored native-decoder comparison permits a maximum difference of three
16-bit PCM units and RMS error below 0.8 units. The observed maximum for every
fixture is one unit. Checksums are verified by corrupting each fixture in the
ordinary Rust-only tests.
