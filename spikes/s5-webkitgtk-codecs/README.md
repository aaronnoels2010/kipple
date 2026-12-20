# Spike S5: video codecs in WebKitGTK (K-3.5)

**Question.** Tauri on Linux uses WebKitGTK, which plays media through GStreamer. Which of
H.264, HEVC and VP9 play with the plugins a stock install has, and which need extra plugins?
The answer decides what `MediaPreview` (K-3.3) promises on Linux.

## Method

1. The `clips` job encodes three 2 s, 320x240, 30 fps clips without audio on ubuntu-latest
   (`h264.mp4` libx264 main, `hevc.mp4` libx265 tagged `hvc1`, `vp9.webm`) and uploads them.
2. The `probe` job runs on `ubuntu:24.04` and `fedora:latest` containers. It installs WebKitGTK
   4.1 and the stock `gstreamer-plugins-base` and `-good`, then runs `probe.py` under Xvfb and a
   D-Bus session. `probe.py` plays each clip in a muted `<video>` and prints, per clip,
   `canPlayType`, whether the playback clock moved, and the media error code.
3. It installs the extra plugins (Ubuntu: libav, bad, ugly; Fedora: RPM Fusion libav,
   bad-freeworld, ugly) and probes again.

Run it by hand: Actions, "Spike S5 · WebKitGTK codecs", Run workflow (once the file is on
`main`), or push a change to the workflow or this folder on `mvp`. The JSON of each run is in
the job summary and the `s5-*` artifacts.

## Results

Run [50628011358](https://github.com/aaronnoels2010/kipple/actions/runs/50628011358) on
2026-12-20 (Ubuntu 24.04: WebKitGTK 2.52.6; Fedora 45: WebKitGTK 2.54.5, GStreamer 1.28.10).
"plays" means the clock passed 0.2 s; "refused" means `play()` rejected with
`NotSupportedError`; "stalls" means `canPlayType` said `probably` but the clock did not move
within 12 s and no media error came.

| Distro        | Plugins                       | H.264   | HEVC   | VP9    |
| ------------- | ----------------------------- | ------- | ------ | ------ |
| Ubuntu 24.04  | stock                         | refused | refused | plays |
| Ubuntu 24.04  | + libav, bad, ugly            | plays   | stalls | plays  |
| Fedora 45     | stock                         | refused | refused | plays |
| Fedora 45     | + libav (free), bad-freeworld, ugly | refused | plays | stalls |

Fedora's own `gstreamer1-plugin-libav` is built on `ffmpeg-free`, which has no H.264 decoder,
so H.264 stays refused there; RPM Fusion's full `ffmpeg` (or `gstreamer1-plugin-openh264`)
is what adds it. That variant was not probed. The two "stalls" cells are single runs with
software rendering in a container and may be timing, not codec support.

## Decision and fallback

Only VP9 plays on a stock install of either distro; H.264 and HEVC need the distro's extra
codec packages. No code changes: a video that does not play shows the "Open in default app"
action of `MediaPreview` (K-3.3, covered by a test), which hands the file to the user's own
player, and `canPlayType` is not trusted because it says `probably` for clips that then stall.
The Linux install notes say that H.264 and HEVC previews need the extra GStreamer plugins.
