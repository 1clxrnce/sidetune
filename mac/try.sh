#!/bin/bash
# Opens SideTune.app with a few songs, uses it, and takes pictures. For GitHub's Macs: it
# replaces the songs of whoever runs it. With "sharp" it only looks at how it's drawn, with
# "slides" (or a name like it) at how smooth the slides are, and with "update" it lets an old
# copy in Applications update itself.
cd "$(dirname "$0")/.."
out=pictures/$1; mkdir -p $out
data="$HOME/Library/Application Support/SideTune"
[ -x hand ] || swiftc -O mac/hand.swift -o hand > pictures/hand.txt 2>&1 || { cat pictures/hand.txt; exit 1; }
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
cost() { echo "$1: processor % and memory:"; top -l 4 -s 2 -pid $app -stats cpu,mem | tail -1; footprint $app | grep -i 'footprint:' | head -1; }

look() {
  start look "edge=right"; ./hand move p 150 160; sleep .5; ./hand windows; shot 1-song
  ./hand click p 254 29; sleep .8; shot 2-options
  ./hand click p 202 29; sleep 2; shot 3-home
  ./hand move s 300 300; sleep 2.5; shot 4-notch; ./hand windows
  cost "at rest"; end "look"; quit
}

use() {
  sw_vers
  ./hand move s 600 600
  start one "edge=right"
  ./hand windows; shot 01-open
  ./hand move p 150 160; sleep .5; shot 02-mouse-on-it
  cost "open"
  ./hand click p 228 29; sleep 2; shot 03-library
  ./hand click p 150 180; sleep 2; shot 04-songs
  ./hand scroll -200; sleep 1; shot 05-scrolled
  ./hand rclick p 120 200; sleep .6; shot 06-menu; ./hand key 53
  ./hand click p 100 29; sleep .6; ./hand type "steve lacy"; sleep 3; shot 08-typed
  ./hand key 0 cmd; ./hand key 8 cmd; ./hand key 9 cmd; ./hand key 9 cmd; sleep .5; shot 09-pasted-twice
  ./hand key 0 cmd; ./hand type "steve lacy"; ./hand key 36; sleep 3; shot 09b-found
  ./hand key 53; sleep .4; ./hand key 53; sleep .4; ./hand click p 202 29; sleep 1; shot 10-home
  end "used it"
  ./hand move s 500 500; sleep 2; shot 12-notch
  # A film of how it grows and shrinks.
  screencapture -x -v -V 6 $out/grow.mov & film=$!
  sleep 2; ./hand move n 0 0; sleep 1.5; ./hand move s 500 500; wait $film
  ./hand move n 0 0; sleep 1; ./hand windows
  ./hand move p 150 5; ./hand drag s 480 60; sleep 1.5; shot 16-dragged-to-the-top
  ./hand windows
  ./hand move s 200 600; sleep 2; shot 17-notch-at-the-top; ./hand windows
  ./hand key 46 ca; sleep 1.5; shot 18-shortcut
  ./hand type "abc"; sleep 1; shot 19-typed-after-shortcut
  ./hand key 46 ca; sleep 1.5; shot 21-shortcut-again
  end "moved it"
  echo "volume and like, before and after the shortcuts:"; sleep 1; grep volume "$data/settings.ini"; grep -o '"liked":\[[^]]\{0,60\}' "$data/library.json" | head -1
  ./hand key 126 ca; sleep .3; ./hand key 126 ca; sleep .5; shot 22a-louder; ./hand key 37 ca; sleep .6; shot 22b-like; sleep 3
  grep volume "$data/settings.ini"; grep -o '"liked":\[[^]]\{0,60\}' "$data/library.json" | head -1
  # The icon: the player comes with one click and goes with the next.
  ./hand icon; sleep 1; shot 22c-icon; ./hand windows; ./hand icon; sleep 1; ./hand windows
  ./hand icon right; sleep .8; shot 22-icon-menu
  # (The last line of the menu is Quit: up from the top.)
  ./hand key 126; sleep .3; ./hand key 36; sleep 2; end "after Quit, this should say gone"
  cat "$data/settings.ini"
  kill -0 $app 2>/dev/null && quit
  start two "edge=left
glassnotch=true"; ./hand move s 600 600; sleep 9; shot 20-notch-at-the-left
  cost "at rest"; end "at rest"
  # Opened a second time, as from the Applications folder.
  open SideTune.app; sleep 2; shot 23-opened-again; pgrep -x SideTune | wc -l; quit; pkill -x SideTune
}
# The theme colours, by hand.
colors() {
  for glass in medium off; do
    start colors "edge=right
glass=$glass"
    ./hand behind 22 & sleep 1.5
    ./hand move p 150 160; ./hand click p 246 29; sleep .6; ./hand click p 150 203; sleep .6; shot 50-$glass-look
    ./hand click p 100 119; sleep .6; shot 51-$glass-from-the-cover
    ./hand click p 44 161; sleep 2.5; shot 52-$glass-pink; grep color= "$data/settings.ini"
    ./hand click p 202 203; sleep 2.5; shot 53-$glass-purple; grep color= "$data/settings.ini"
    ./hand move p 100 245; ./hand drag p 130 245; sleep 2.5; shot 54-$glass-own; grep color= "$data/settings.ini"
    ./hand click p 202 29; sleep 1.5; shot 55-$glass-home
    end "colours, glass $glass"; quit; wait $!
  done
}

# In and out again and again, then up and down a list.
slides() {
  start slides "edge=right"
  for i in 1 2 3 4 5 6; do ./hand move s 400 600; sleep 1.6; ./hand move n 0 0; sleep 1.4; done
  end "$1"; quit
  python3 mac/frames.py $out/slides.log
  # The results of a search, scrolled with two fingers.
  start scroll "edge=right"; ./hand move p 150 160; ./hand click p 100 29; sleep .5; ./hand type "steve lacy"; ./hand key 36; sleep 5
  ./hand move p 150 250; sleep .5; shot 70-before
  echo "from here" >> $out/scroll.log
  for i in 1 2 3; do ./hand flick >> $out/scroll.log; [ $i = 1 ] && shot 71-after; done
  end "scroll, $1"; quit
  python3 mac/frames.py $out/scroll.log scroll
  cp $out/slides.log $out/slides.txt; sed -i '' -e '/^frame /d' -e '/^paint /d' $out/slides.log; cp $out/scroll.log $out/scroll.txt; rm $out/scroll.log
}

update() {
  sw_vers
  app_is=/Applications/SideTune.app
  is() { /usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" $app_is/Contents/Info.plist; }
  rm -rf $app_is "$data"; ditto SideTune.app $app_is; mkdir -p "$data"; cp mac/songs/*.json "$data/"; echo "edge=right" > "$data/settings.ini"
  # The list of checksums, which 0.12.0 doesn't have yet.
  mkdir -p sums; curl -sL https://github.com/1clxrnce/sidetune/releases/download/v0.12.0/SideTune-Mac.zip -o sums/SideTune-Mac.zip
  (cd sums && shasum -a 256 SideTune-Mac.zip | tee SHA256SUMS)
  python3 -m http.server 8765 --bind 127.0.0.1 --directory sums > /dev/null 2>&1 & list=$!
  sleep 5; echo "before: $(is)"
  open $app_is; sleep 3; was=$(pgrep -x SideTune); ./hand move p 150 160
  sleep 17; ./hand move p 150 170; shot 60-it-says-so; ./hand windows
  # (The message may have left already. In the options the button stays.)
  ./hand click p 246 29; sleep .6; shot 60b-options; ./hand click p 150 119; sleep .7; shot 61-coming
  for i in $(seq 60); do [ "$(is 2>/dev/null)" != 0.11.9 ] && break; sleep 1; done
  sleep 1; shot 62-a-moment-later; sleep 6; ./hand move p 150 160; sleep 1; shot 63-after
  echo "after: $(is), opened again: $was -> $(pgrep -x SideTune)"
  codesign --verify --strict $app_is && echo "signature fine"
  ls -A /Applications | grep -i sidetune
  pkill -x SideTune; kill $list; sleep 1; rm -rf $app_is
}

# Glass, in front of something bright, and full screens.
behind() {
  ./hand move s 200 300
  for glass in clear medium frosted off; do
    start glass "edge=right
glass=$glass
glassnotch=true"
    ./hand behind 9 & sleep 1.5; ./hand move p 150 160; sleep 1.5; shot 40-$glass-song
    ./hand click p 202 29; sleep 1.5; shot 41-$glass-home
    if [ $glass = medium ]; then ./hand move s 200 300; sleep 2; shot 42-glass-notch; fi
    wait $!; quit
  done
  start full "edge=right"; ./hand move s 200 300; sleep 5; ./hand full 9 & sleep 4.5
  echo "full screen: only the icon, or nothing"; ./hand windows; ./hand bar; shot 43-full
  ./hand key 46 ca; sleep 1; echo "after the shortcut the same"; ./hand windows; shot 44-full-shortcut
  sleep 5; echo "afterwards the notch is back"; ./hand windows; shot 45-after-full; end full; quit
}
case "$1" in
  glass) behind ;;
  colors) colors ;;
  sharp) look ;;
  slides*) slides "$1" ;;
  update) update ;;
  *) use ;;
esac > $out/what-happened.txt 2>&1
cp ~/Library/Logs/DiagnosticReports/SideTune* $out/ 2>/dev/null
cat $out/what-happened.txt $out/*.log
