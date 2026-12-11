//! The stand-in FFmpeg's device listing, as each system's approved media profile asks for
//! it: two audio inputs, `Mic` (uid `mic`) and `Loop` (uid `loop`). AVFoundation lists on
//! stderr and fails; `ffmpeg -sources pulse` (Linux) lists on stdout. A capture is timed
//! (`-t`, AVFoundation) or counted in samples (`atrim=end_sample`, PulseAudio).
#![allow(dead_code)]

const LISTS: &str = r#"case "$*" in
  *list_devices*) printf '[av] AVFoundation audio devices:\n[av] [0] Mic [uid:mic]\n[av] [1] Loop [uid:loop]\n' >&2; exit 1;;
  *"-sources pulse"*) printf 'Auto-detected sources for pulse:\n* mic [Mic]\n  loop [Loop]\n'; exit 0;;
esac
n=0; prev=""; per=4
for a in "$@"; do
  [ "$prev" = "-t" ] && n=$a
  case "$a" in *atrim=end_sample=*) s=${a##*end_sample=}; n=$((${s%%[[]*} / 16000));; esac
  [ "$a" = "-ac" ] && per=2; prev=$a
done
"#;

/// A stand-in FFmpeg: the listing, then `body` (what it does when it captures), with `n` the
/// seconds the plan captures (timed by `-t` or counted by `atrim=end_sample`) and `per` the
/// bytes of a frame (4: two tracks; 2: one, `-ac 1`).
pub fn script(body: &str) -> String {
    format!("#!/bin/sh\n{LISTS}{body}")
}
