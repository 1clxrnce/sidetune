#!/bin/bash
# Opens SideTune.app with a few songs, uses it, and takes pictures. For GitHub's Macs: it
# replaces the songs of whoever runs it.
cd "$(dirname "$0")/.."
out=pictures; mkdir -p $out
data="$HOME/Library/Application Support/SideTune"
swiftc -O mac/hand.swift -o hand
exe=$PWD/SideTune.app/Contents/MacOS/SideTune
shot() { screencapture -x $out/$1.png || echo "no picture $1"; }
start() {
  rm -rf "$data"; mkdir -p "$data"; cp mac/songs/*.json "$data/"
  printf '%s\n' "$2" > "$data/settings.ini"
  "$exe" >> $out/$1.log 2>&1 & app=$!
  sleep 4
}
end() { kill -0 $app 2>/dev/null && echo "$1: still running" || echo "$1: GONE"; }
quit() { kill $app; wait $app 2>/dev/null; }
{
  sw_vers
  ./hand move s 600 600
  start one "edge=right"
  ./hand windows; shot 01-open
  ./hand move p 150 160; sleep .5; shot 02-mouse-on-it
  ps -o rss=,%cpu= -p $app
  ./hand click p 228 29; sleep 3; shot 03-library
  ./hand click p 150 180; sleep 3; shot 04-songs
  ./hand scroll -200; sleep 1; shot 05-scrolled
  ./hand rclick p 120 200; sleep .6; shot 06-menu
  ./hand key 53; sleep .3
  ./hand click p 254 29; sleep .8; shot 07-options
  ./hand click p 100 29; sleep .6; ./hand type "steve lacy"; sleep 4; shot 08-typed
  ./hand key 36; sleep 4; shot 09-found
  ./hand key 53; sleep .4; ./hand key 53; sleep .4; ./hand click p 202 29; sleep 1; shot 10-home
  end "used it"
  ./hand move s 500 500; sleep .15; shot 11-leaving; sleep 2; shot 12-notch
  ./hand windows
  ./hand move n 0 0; sleep .25; shot 13-on-the-notch; sleep .12; shot 14-growing; sleep 1.2; shot 15-back
  ./hand windows
  ./hand move p 150 400; ./hand move p 14 200; ./hand drag s 480 60; sleep 1.5; shot 16-dragged-to-the-top
  ./hand windows
  ./hand move s 200 600; sleep 2; shot 17-notch-at-the-top
  ./hand key 46 ca; sleep 1.5; shot 18-shortcut; ./hand windows
  ./hand type "abc"; sleep .5; shot 19-typed-after-shortcut
  ps -o rss=,%cpu= -p $app; top -l 2 -pid $app -stats cpu,mem | tail -1
  end "moved it"; quit
  start two "edge=left"; ./hand move s 600 600; sleep 9; shot 20-notch-at-the-left
  top -l 3 -pid $app -stats cpu,mem | tail -1
  end "at rest"; quit
  ./hand sharp
  start three "edge=right"; ./hand move p 150 200; sleep .5; ./hand windows; shot 30-sharp
  ./hand click p 254 29; sleep .8; shot 31-sharp-options
  ./hand move s 300 300; sleep 2.5; shot 32-sharp-notch
  end "sharp"; quit
} > $out/what-happened.txt 2>&1
cp ~/Library/Logs/DiagnosticReports/SideTune* $out/ 2>/dev/null
cat $out/what-happened.txt $out/*.log
