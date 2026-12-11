#!/bin/sh
# cpt's `app-window` backend for Linux on X11: a picture of one window of an app, chosen by
# its window class (the class of WM_CLASS, as `xprop WM_CLASS` gives it second) and a part
# of its title, whether it is in front or not.
#
#   linux-app-window.sh <window-class> <title-part or ""> <absolute-output.png>
#
# Writes the PNG and prints the window it took: `class<TAB>title<TAB>window-id`. Of the
# app's visible windows whose title holds the part, it takes the largest (a meeting's window
# over its chat list). Exit 3: no such window. Needs xdotool, xprop and ImageMagick's
# import, and DISPLAY. Without a compositor X11 keeps no picture of a covered window: what
# covers it is taken too (Wayland gives no app a window of another; there is no backend for
# it).
# Not tested in CI (no screen there): see projects/playground/README.md for the manual check.
set -eu
[ $# -eq 3 ] && [ -n "$1" ] || { echo 'usage: linux-app-window.sh <window-class> <title-part or ""> <absolute-output.png>' >&2; exit 2; }
class=$1 part=$2 out=$3
case $out in /*) ;; *) echo "the output must be an absolute path" >&2; exit 2 ;; esac
best="" best_area=0 best_title=""
# The window's class (xdotool before 3.2021 has no getwindowclassname).
class_of() { xprop -id "$1" -notype -f WM_CLASS 8s ' $1\n' WM_CLASS 2>/dev/null | sed -n 's/^WM_CLASS "\(.*\)"$/\1/p'; }
for id in $(xdotool search --onlyvisible --name '' 2>/dev/null); do
  [ "$(class_of "$id")" = "$class" ] || continue
  title=$(xdotool getwindowname "$id" 2>/dev/null) || continue
  [ -n "$title" ] || continue
  case $title in *"$part"*) ;; *) continue ;; esac
  # A tab or another control character in the title would break the one-line answer.
  [ "$(printf '%s' "$title" | tr -d '[:cntrl:]')" = "$title" ] || continue
  eval "$(xdotool getwindowgeometry --shell "$id")"
  area=$((WIDTH * HEIGHT))
  if [ "$area" -gt "$best_area" ]; then best=$id best_area=$area best_title=$title; fi
done
[ -n "$best" ] || { echo "no window of $class on screen with that title" >&2; exit 3; }
import -window "$best" "png:$out"
printf '%s\t%s\t%s\n' "$class" "$best_title" "$best"
