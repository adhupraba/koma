#!/bin/sh
# Regenerates the synthetic test clips of koma-ffmpeg in this folder.
# Needs an ffmpeg with libx264, libx265, libaom-av1, libopus, aac, ac3, flac, srt and png.
# The system ffmpeg is used only as a tool: it is never linked or shipped.
# Usage: sh generate.sh   (run from anywhere; files are written next to this script)
set -eu

here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$here"

ff() { ffmpeg -y -hide_banner -loglevel error "$@"; }
V="-f lavfi -i testsrc2=size=320x240:rate=25:duration=2"

# --- cover.png -----------------------------------------------------------
ff -f lavfi -i testsrc2=size=64x64:rate=1 -frames:v 1 cover.png

# --- h264-aac.mp4 and h264-aac.ts ----------------------------------------
ff $V -f lavfi -i sine=frequency=440:sample_rate=48000:duration=2 \
  -c:v libx264 -preset veryfast -crf 30 -g 25 -keyint_min 25 -sc_threshold 0 -pix_fmt yuv420p \
  -vf setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv \
  -c:a aac -b:a 96k -ac 2 -movflags +faststart h264-aac.mp4
ff -i h264-aac.mp4 -c copy -f mpegts h264-aac.ts

# --- hevc10-features.mkv -------------------------------------------------
cat > "$tmp/forced.srt" <<'EOF'
1
00:00:00,200 --> 00:00:00,800
Sign one

2
00:00:01,000 --> 00:00:01,800
Sign two
EOF
cat > "$tmp/chapters.txt" <<'EOF'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=1000
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=1000
END=2000
title=Ending
EOF
ff $V \
  -f lavfi -i sine=frequency=440:sample_rate=48000:duration=2 \
  -f lavfi -i sine=frequency=880:sample_rate=48000:duration=2 \
  -i "$tmp/forced.srt" -i "$tmp/chapters.txt" \
  -map 0:v -map 1:a -map 2:a -map 3:s -map_chapters 4 \
  -c:v libx265 -preset ultrafast -crf 32 -pix_fmt yuv420p10le -profile:v main10 \
  -x265-params keyint=25:min-keyint=25:log-level=error \
  -filter:v setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:a:0 ac3 -b:a:0 192k -filter:a:0 'aformat=channel_layouts=5.1(side)' \
  -c:a:1 aac -b:a:1 64k -filter:a:1 aformat=channel_layouts=stereo \
  -c:s srt \
  -metadata:s:a:0 language=eng -metadata:s:a:0 title=Main \
  -metadata:s:a:1 language=jpn -metadata:s:a:1 title=Commentary \
  -metadata:s:s:0 language=eng -metadata:s:s:0 title=Signs \
  -disposition:v:0 default -disposition:a:0 default -disposition:a:1 0 -disposition:s:0 forced \
  -attach cover.png -metadata:s:t:0 mimetype=image/png \
  hevc10-features.mkv

# --- av1-flac.mkv and sine-1000-500-s16le.raw ----------------------------
S2="-f lavfi -i sine=frequency=1000:sample_rate=48000:duration=1 -f lavfi -i sine=frequency=500:sample_rate=48000:duration=1"
ff -f lavfi -i testsrc2=size=320x240:rate=25:duration=1 $S2 \
  -filter_complex '[1][2]amerge=inputs=2[a]' -map 0:v -map '[a]' \
  -c:v libaom-av1 -cpu-used 8 -crf 45 -g 25 -pix_fmt yuv420p -c:a flac av1-flac.mkv
ff $S2 -filter_complex '[0][1]amerge=inputs=2[a]' -map '[a]' -c:a pcm_s16le -f s16le sine-1000-500-s16le.raw

# --- channels-fr-fl.mov --------------------------------------------------
ff -f lavfi -i sine=frequency=440:sample_rate=8000:duration=0.1 \
  -f lavfi -i sine=frequency=880:sample_rate=8000:duration=0.1 \
  -filter_complex '[0][1]amerge=inputs=2,channelmap=map=0|1:channel_layout=FR+FL' \
  -c:a pcm_s16le channels-fr-fl.mov

# --- streams-257.mkv -----------------------------------------------------
cat > "$tmp/one.srt" <<'EOF'
1
00:00:00,000 --> 00:00:00,500
x
EOF
set --
i=0
while [ "$i" -lt 257 ]; do set -- "$@" -map 0:s; i=$((i + 1)); done
ff -i "$tmp/one.srt" "$@" -c:s srt streams-257.mkv

# --- opus.ogg ------------------------------------------------------------
ff -f lavfi -i sine=frequency=440:sample_rate=48000:duration=0.5 -c:a libopus -b:a 24k opus.ogg

# --- hdr10-meta.mkv, hlg.mkv, sd601.mp4 and chroma-centre.mkv -----------
# One second, ten frames each: HDR10 with static metadata, HLG, BT.601 SD and centre chroma siting.
V10="-f lavfi -i testsrc2=size=320x240:rate=10:duration=1"
X265="-c:v libx265 -preset ultrafast -crf 32 -pix_fmt yuv420p10le -profile:v main10"
X264="-c:v libx264 -preset veryfast -crf 30 -pix_fmt yuv420p"
ff $V10 $X265 \
  -x265-params 'log-level=error:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400' \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv hdr10-meta.mkv
ff $V10 $X265 -x265-params log-level=error \
  -vf setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc:range=tv hlg.mkv
ff -f lavfi -i testsrc2=size=720x576:rate=10:duration=1 $X264 \
  -vf setparams=color_primaries=bt470bg:colorspace=bt470bg:range=tv sd601.mp4
ff $V10 $X264 -vf setparams=chroma_location=center chroma-centre.mkv

# --- square.dsf (hand-written; no FFmpeg CLI writes DSD) -----------------
byte() { printf "$(printf '\\%03o' "$1")"; }
le() { # le N BYTES: N as little-endian over BYTES bytes
  n=$1; k=$2
  while [ "$k" -gt 0 ]; do byte $((n % 256)); n=$((n / 256)); k=$((k - 1)); done
}
rep() { # rep COUNT FILE: write FILE COUNT times to stdout
  c=$1; while [ "$c" -gt 0 ]; do cat "$2"; c=$((c - 1)); done
}
dd if=/dev/zero bs=64 count=1 2>/dev/null | tr '\000' '\377' > "$tmp/ff64"
dd if=/dev/zero bs=64 count=1 2>/dev/null > "$tmp/00_64"
cat "$tmp/ff64" "$tmp/00_64" > "$tmp/ch0.unit"            # 128 bytes
rep 32 "$tmp/ch0.unit" > "$tmp/ch0.block"                 # 4096 bytes
dd if=/dev/zero bs=128 count=1 2>/dev/null | tr '\000' '\377' > "$tmp/ff128"
dd if=/dev/zero bs=128 count=1 2>/dev/null > "$tmp/00_128"
cat "$tmp/ff128" "$tmp/00_128" > "$tmp/ch1.unit"          # 256 bytes
rep 16 "$tmp/ch1.unit" > "$tmp/ch1.block"                 # 4096 bytes
{
  printf 'DSD '; le 28 8; le 16476 8; le 0 8
  printf 'fmt '; le 52 8; le 1 4; le 0 4; le 2 4; le 2 4; le 2822400 4; le 1 4
  le 65536 8; le 4096 4; le 0 4
  printf 'data'; le $((12 + 16384)) 8
  cat "$tmp/ch0.block" "$tmp/ch1.block" "$tmp/ch0.block" "$tmp/ch1.block"
} > square.dsf

# --- generated.txt -------------------------------------------------------
{
  ffmpeg -version | head -n 1
  ffmpeg -hide_banner -encoders 2>/dev/null |
    awk '$2=="libx264"||$2=="libx265"||$2=="libaom-av1"||$2=="libopus"||$2=="aac"||$2=="ac3"||$2=="flac"||$2=="srt"||$2=="png"{print $2}' | sort
} > generated.txt
