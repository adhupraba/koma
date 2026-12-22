#!/bin/sh
# Regenerates the synthetic test clips of koma-ffmpeg in this folder.
# Needs an ffmpeg with libx264, libx265, libaom-av1, libopus, aac, ac3, flac, srt, ass, png, dvdsub, dvbsub and
# mov_text.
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

# --- hdr10-cuts.mkv ------------------------------------------------------
# Four seconds: 96 frames at 24 fps, 640x360 HEVC Main 10, BT.2020, PQ,
# mastering 1000 cd/m2, MaxCLL 1000. The pixel values below are the source
# PQ code values (setparams only tags the stream); after CRF 32 encoding the
# decoded codes differ by up to about 7 (frame 59 box 716, dark box 506-508,
# backgrounds 280-283), so tests need a tolerance. With the SMPTE ST 2084
# inverse EOTF (m1=2610/16384, m2=2523/4096*128, c1=3424/4096,
# c2=2413/4096*32, c3=2392/4096*32) and 10-bit limited luma 64 + 876*PQ:
#   5 cd/m2 -> PQ 0.247848 -> 281; 100 cd/m2 -> PQ 0.508078 -> 509;
#   1000 cd/m2 -> PQ 0.751827 -> 723.
# A centred 320x180 box covers X in [160, 480), Y in [90, 270).
#   frames  0-11: dark, 5 cd/m2 background, 100 cd/m2 box.
#   frame  12:    hard cut to bright, 100 cd/m2 background, 1000 cd/m2 box
#                 (frames 12-23).
#   frame  24:    hard cut back to dark (frames 24-35).
#   frame  36:    the box grows 100 -> 1000 cd/m2 over 1 s, frames 36-59,
#                 code 509 + floor((N-36)*214/23 + 0.5).
#   frames 60, 72, 84: single-frame 1000 cd/m2 full-frame flashes, 0.5 s
#                 apart; every other frame of 60-95 is the dark scene.
# Keyframes start at the cuts, the ramp start and the flashes:
# 0, 12, 24, 36, 60, 72, 84.
ff -f lavfi -i color=c=black:size=640x360:rate=24:duration=4 \
  -vf "format=yuv420p10le,geq=lum='if(eq(N,60)+eq(N,72)+eq(N,84),723,if(between(X,160,479)*between(Y,90,269),if(lt(N,12),509,if(lt(N,24),723,if(lt(N,36),509,if(lt(N,60),509+floor((N-36)*214/23+0.5),509)))),if(lt(N,12),281,if(lt(N,24),509,281))))':cb='512':cr='512',setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv" \
  $X265 \
  -x265-params 'log-level=error:keyint=24:min-keyint=1:scenecut=0:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,1000' \
  -force_key_frames 'expr:eq(n,12)+eq(n,24)+eq(n,36)+eq(n,60)+eq(n,72)+eq(n,84)' \
  hdr10-cuts.mkv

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

# --- subtitle sidecars and subs-ass-font.mkv -----------------------------
cat > subs-srt.srt <<'EOF'
1
00:00:00,200 --> 00:00:00,800
Hello, Koma.

2
00:00:01,000 --> 00:00:01,800
Second line.
EOF
cat > subs-webvtt.vtt <<'EOF'
WEBVTT

00:00:00.200 --> 00:00:00.800
Hello, Koma.

00:00:01.000 --> 00:00:01.800
Second line.
EOF
cat > subs-ass.ass <<'EOF'
[Script Info]
ScriptType: v4.00+
PlayResX: 320
PlayResY: 240
WrapStyle: 0
ScaledBorderAndShadow: yes
YCbCr Matrix: None

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Instrument Sans,24,&H00FFFFFF,&H00FFFFFF,&H26000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,16,16,18,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.20,0:00:00.80,Default,,0,0,0,,Hello, Koma.
Dialogue: 0,0:00:01.00,0:00:01.80,Default,,0,0,0,,Second line.
EOF
cat > subs-ttml.ttml <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<tt xmlns="http://www.w3.org/ns/ttml" xml:lang="en">
  <body>
    <div>
      <p begin="0.2s" end="0.8s">Hello, Koma.</p>
      <p begin="1.0s" end="1.8s">Second line.</p>
    </div>
  </body>
</tt>
EOF
cat > subs-microdvd.sub <<'EOF'
{5}{20}Hello, Koma.
{25}{45}Second line.
EOF
python3 - <<'PY'
from pathlib import Path
cp1251 = "1\n00:00:00,200 --> 00:00:00,800\nПривет\n\n2\n00:00:01,000 --> 00:00:01,800\nSecond line.\n"
shift_jis = "1\n00:00:00,200 --> 00:00:00,800\nこんにちは\n\n2\n00:00:01,000 --> 00:00:01,800\nSecond line.\n"
utf16le = "1\n00:00:00,200 --> 00:00:00,800\nHello, Koma.\n\n2\n00:00:01,000 --> 00:00:01,800\nSecond line.\n"
Path("subs-cp1251.srt").write_bytes(cp1251.encode("cp1251"))
Path("subs-shift_jis.srt").write_bytes(shift_jis.encode("shift_jis"))
Path("subs-utf16le.srt").write_bytes(b"\xff\xfe" + utf16le.encode("utf-16-le"))
PY
ff $V -i subs-ass.ass \
  -map 0:v -map 1:s \
  -c:v libx264 -preset veryfast -crf 30 -g 25 -keyint_min 25 -sc_threshold 0 -pix_fmt yuv420p \
  -vf setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv \
  -c:s ass \
  -metadata:s:s:0 language=eng -metadata:s:s:0 title=Typeset \
  -attach ../../../../assets/fonts/InstrumentSans-Medium.ttf \
  -metadata:s:t:0 mimetype=application/x-truetype-font \
  -metadata:s:t:0 filename=InstrumentSans-Medium.ttf \
  -fflags +bitexact -bitexact \
  subs-ass-font.mkv

# --- subs-pgs.sup, subs-bitmap.mkv and subs-movtext.mp4 ------------------
# A hand-written PGS stream (no FFmpeg CLI encodes PGS), 320x240: a 64x16 bitmap at (40,180) from 0.2 to 0.8 s, then
# a forced 32x8 one at (100,20) from 1.0 to 1.8 s. In the two display sets that show an object, the window, palette,
# object and end segments come 10 ms after the presentation segment, so a .sup demuxer gives them later packet times.
python3 - <<'PY'
import struct
from pathlib import Path

PRESENTATION, WINDOW, PALETTE, OBJECT, END = 0x16, 0x17, 0x14, 0x15, 0x80
WIDTH, HEIGHT = 320, 240


def segment(pts, kind, body):
    return b"PG" + struct.pack(">IIBH", pts, 0, kind, len(body)) + body


def presentation(number, state, objects):
    body = struct.pack(">HHBHBBBB", WIDTH, HEIGHT, 0x10, number, state, 0, 0, len(objects))
    for x, y, flags in objects:
        body += struct.pack(">HBBHH", 0, 0, flags, x, y)
    return body


def window(x, y, width, height):
    return struct.pack(">BBHHHH", 1, 0, x, y, width, height)


def bitmap(width, height):
    # Run-length lines of palette index 1, each ended by a zero pair.
    run = bytes([0, 0x80 | width, 1]) if width < 64 else bytes([0, 0xC0 | width >> 8, width & 0xFF, 1])
    rle = (run + bytes(2)) * height
    size = struct.pack(">I", len(rle) + 4)[1:]
    return struct.pack(">HBB", 0, 0, 0xC0) + size + struct.pack(">HH", width, height) + rle


def show(pts, number, x, y, width, height, flags):
    later = pts + 900
    return (
        segment(pts, PRESENTATION, presentation(number, 0x80, [(x, y, flags)]))
        + segment(later, WINDOW, window(x, y, width, height))
        + segment(later, PALETTE, bytes([0, 0, 1, 235, 128, 128, 255]))
        + segment(later, OBJECT, bitmap(width, height))
        + segment(later, END, b"")
    )


def clear(pts, number, x, y, width, height):
    return (
        segment(pts, PRESENTATION, presentation(number, 0, []))
        + segment(pts, WINDOW, window(x, y, width, height))
        + segment(pts, END, b"")
    )


Path("subs-pgs.sup").write_bytes(
    show(18000, 0, 40, 180, 64, 16, 0)
    + clear(72000, 1, 40, 180, 64, 16)
    + show(90000, 2, 100, 20, 32, 8, 0x40)
    + clear(162000, 3, 100, 20, 32, 8)
)
PY
BITEXACT="-fflags +bitexact -bitexact"
H264="-c:v libx264 -preset veryfast -crf 30 -g 25 -keyint_min 25 -sc_threshold 0 -pix_fmt yuv420p \
  -vf setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv"
# The same PGS stream three times: copied, and as VobSub and DVB subtitles.
ff -copyts -fix_sub_duration -i subs-pgs.sup -copyts $V \
  -map 1:v -map 0:s -map 0:s -map 0:s \
  $H264 \
  -c:s:0 copy -c:s:1 dvdsub -c:s:2 dvbsub -s:s 320x240 \
  -metadata:s:s:0 language=eng -metadata:s:s:1 language=fre -metadata:s:s:2 language=ger \
  $BITEXACT subs-bitmap.mkv
ff $V -i subs-srt.srt \
  -map 0:v -map 1:s \
  $H264 \
  -c:s mov_text -metadata:s:s:0 language=fre \
  $BITEXACT subs-movtext.mp4

# --- generated.txt -------------------------------------------------------
{
  ffmpeg -version | head -n 1
  ffmpeg -hide_banner -encoders 2>/dev/null |
    awk '$2=="libx264"||$2=="libx265"||$2=="libaom-av1"||$2=="libopus"||$2=="aac"||$2=="ac3"||$2=="flac"||$2=="srt"||$2=="ass"||$2=="png"||$2=="dvdsub"||$2=="dvbsub"||$2=="mov_text"{print $2}' | sort
} > generated.txt
