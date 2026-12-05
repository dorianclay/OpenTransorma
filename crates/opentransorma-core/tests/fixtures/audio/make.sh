#!/bin/sh
# Regenerates the audio fixtures: half a second of a quiet 440 Hz stereo sine in every
# format the player must decode. Needs an ffmpeg built with libmp3lame and libopus.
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
