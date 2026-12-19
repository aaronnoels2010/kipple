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

Run it by hand: Actions, "Spike S5 · WebKitGTK codecs", Run workflow. It runs on
`workflow_dispatch` only. The JSON of each run is in the job summary and the `s5-*` artifacts.

## Results

Not run yet.

| Distro        | Plugins            | H.264 | HEVC | VP9 |
| ------------- | ------------------ | ----- | ---- | --- |
| Ubuntu 24.04  | stock              |       |      |     |
| Ubuntu 24.04  | + libav, bad, ugly |       |      |     |
| Fedora latest | stock              |       |      |     |
| Fedora latest | + RPM Fusion       |       |      |     |

## Decision and fallback

Fill in after the run. Whatever the outcome, a video that fails to play shows the "Open in
default app" action of `MediaPreview`, which hands the file to the user's own player. If a
codec fails on stock installs, the docs say so and no code changes.
