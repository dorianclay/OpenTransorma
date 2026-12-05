#!/bin/sh
# Regenerates the audio fixtures: half a second of a quiet 440 Hz stereo sine in every
# format the player must decode. Needs an ffmpeg built with libmp3lame and libopus
# (and, for the iTunSMPB gapless pair, macOS's afconvert).
set -eu
cd "$(dirname "$0")"
src="sine=frequency=440:sample_rate=44100:duration=0.5"
enc() {
  out=$1
  shift
  ffmpeg -loglevel error -y -f lavfi -i "$src" -ac 2 -map_metadata -1 \
    -fflags +bitexact -flags:a +bitexact "$@" "$out"
}
enc tone.mp3 -c:a libmp3lame -b:a 64k
enc tone-aac.m4a -c:a aac -b:a 64k
enc tone-alac.m4a -c:a alac
enc tone.flac -c:a flac
enc tone.ogg -c:a vorbis -strict experimental
enc tone.opus -c:a libopus -b:a 48k
enc tone.wav -c:a pcm_s16le
enc tone.aiff -c:a pcm_s16be

# Gapless pairs: one second of a mono 440 Hz sine split at an arbitrary sample (26 583,
# not a packet boundary) into two Songs, "-a" and "-b". Played back to back they must
# rejoin into the unbroken sine. The m4a pair from ffmpeg carries an edit list; the pair
# from afconvert (macOS only) carries iTunSMPB instead.
whole="sine=frequency=440:sample_rate=44100:duration=1"
split=26583
tmp=$(mktemp -d)
ffmpeg -loglevel error -y -f lavfi -i "$whole" -af "atrim=end_sample=$split" \
  -c:a pcm_s16le "$tmp/a.wav"
ffmpeg -loglevel error -y -f lavfi -i "$whole" \
  -af "atrim=start_sample=$split,asetpts=N/SR/TB" -c:a pcm_s16le "$tmp/b.wav"
for part in a b; do
  gap() {
    out=$1
    shift
    ffmpeg -loglevel error -y -i "$tmp/$part.wav" -map_metadata -1 \
      -fflags +bitexact -flags:a +bitexact "$@" "$out"
  }
  gap "gapless-$part.mp3" -c:a libmp3lame -b:a 128k
  gap "gapless-$part.m4a" -c:a aac -b:a 128k
  gap "gapless-$part.flac" -c:a flac
  if command -v afconvert >/dev/null; then
    afconvert -f m4af -d aac -b 128000 "$tmp/$part.wav" "gapless-itunes-$part.m4a"
  fi
done
rm -r "$tmp"
