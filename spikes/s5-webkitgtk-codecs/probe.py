#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Spike S5 (K-3.5): which video codecs does WebKitGTK play, with the GStreamer plugins this
machine has? Loads the clips in a real WebKitGTK webview (what Tauri uses on Linux), plays each
in a muted <video> and prints one JSON object: per clip `canPlayType`, whether the playback
clock moved, and the media error code if there was one.

Usage: probe.py CLIPS_DIR   (run under xvfb-run and dbus-run-session)
"""
import json
import os
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import GLib, Gtk, WebKit2  # noqa: E402

# id, MIME type with codec string (what the player would ask canPlayType), file name.
CLIPS = [
    ("h264", 'video/mp4; codecs="avc1.4d401e"', "h264.mp4"),
    ("hevc", 'video/mp4; codecs="hvc1.1.6.L93.B0"', "hevc.mp4"),
    ("vp9", 'video/webm; codecs="vp9"', "vp9.webm"),
]
PER_CLIP_TIMEOUT_MS = 12000
WHOLE_RUN_TIMEOUT_S = 45

PAGE = """<!doctype html><meta charset="utf-8"><body><script>
const clips = %s;
const out = {};
let pending = clips.length;
for (const c of clips) {
  const v = document.createElement('video');
  v.muted = true;
  v.preload = 'auto';
  const r = out[c.id] = { canPlayType: v.canPlayType(c.type), played: false, error: null };
  let finished = false;
  const finish = () => {
    if (finished) return;
    finished = true;
    if (--pending === 0) document.title = 'RESULT:' + JSON.stringify(out);
  };
  v.addEventListener('timeupdate', () => { if (!r.played && v.currentTime > 0.2) { r.played = true; finish(); } });
  v.addEventListener('error', () => { r.error = v.error ? v.error.code : -1; finish(); });
  setTimeout(finish, %d);
  v.src = c.file;
  document.body.appendChild(v);
  v.play().catch((e) => { r.error = 'play:' + e.name; finish(); });
}
</script>"""


def main():
    clips_dir = os.path.abspath(sys.argv[1])
    page = os.path.join(clips_dir, "probe.html")
    with open(page, "w", encoding="utf-8") as f:
        f.write(PAGE % (json.dumps([{"id": i, "type": t, "file": n} for i, t, n in CLIPS]), PER_CLIP_TIMEOUT_MS))

    settings = WebKit2.Settings()
    settings.set_media_playback_requires_user_gesture(False)
    settings.set_allow_file_access_from_file_urls(True)
    view = WebKit2.WebView.new_with_settings(settings)
    window = Gtk.Window()
    window.add(view)
    window.show_all()

    result = {}

    def on_title(webview, _param):
        title = webview.get_title() or ""
        if title.startswith("RESULT:"):
            result.update(json.loads(title[len("RESULT:"):]))
            Gtk.main_quit()

    view.connect("notify::title", on_title)
    GLib.timeout_add_seconds(WHOLE_RUN_TIMEOUT_S, Gtk.main_quit)
    view.load_uri("file://" + page)
    Gtk.main()

    print(json.dumps({
        "webkitgtk": "%d.%d.%d" % (
            WebKit2.get_major_version(), WebKit2.get_minor_version(), WebKit2.get_micro_version()),
        "clips": result or "no result: the page never finished",
    }, indent=2))
    return 0 if result else 1


if __name__ == "__main__":
    sys.exit(main())
