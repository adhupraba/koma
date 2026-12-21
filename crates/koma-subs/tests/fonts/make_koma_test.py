#!/usr/bin/env python3
"""Generates the synthetic KomaTest.ttf font used by koma-subs tests.

Pure Python standard library; timestamps are zero so output is byte-identical across runs.
"""

from pathlib import Path
import struct


def pad4(data: bytes) -> bytes:
    rem = len(data) % 4
    return data if rem == 0 else data + b"\x00" * (4 - rem)


def checksum(data: bytes) -> int:
    padded = pad4(data)
    words = struct.unpack(f">{len(padded) // 4}I", padded)
    return sum(words) & 0xFFFFFFFF


def build_name_table() -> bytes:
    entries = [
        (1, "Koma Test"),
        (2, "Regular"),
        (3, "Koma Test Regular"),
        (4, "Koma Test"),
        (6, "KomaTest-Regular"),
    ]
    records = []
    strings = bytearray()

    # Records must be sorted by (platformID, encodingID, languageID, nameID).
    for name_id, text in entries:
        encoded = text.encode("ascii")
        records.append((1, 0, 0, name_id, len(encoded), len(strings)))
        strings.extend(encoded)

    for name_id, text in entries:
        encoded = text.encode("utf-16-be")
        records.append((3, 1, 0x0409, name_id, len(encoded), len(strings)))
        strings.extend(encoded)

    header = struct.pack(">HHH", 0, len(records), 6 + 12 * len(records))
    body = b"".join(struct.pack(">HHHHHH", *rec) for rec in records)
    return header + body + bytes(strings)


def build_cmap_table() -> bytes:
    # Format 4 subtable mapping U+0041 ('A') -> glyph 1, plus sentinel U+FFFF.
    seg_count = 2
    seg_count_x2 = seg_count * 2
    search_range = 4  # 2 * 2^floor(log2(2))
    entry_selector = 1
    range_shift = seg_count_x2 - search_range

    end_code = struct.pack(">HH", 0x0041, 0xFFFF)
    reserved_pad = struct.pack(">H", 0)
    start_code = struct.pack(">HH", 0x0041, 0xFFFF)
    id_delta = struct.pack(">hh", 1 - 0x0041, 1)
    id_range_offset = struct.pack(">HH", 0, 0)

    subtable_body = (
        struct.pack(">HHHH", seg_count_x2, search_range, entry_selector, range_shift)
        + end_code
        + reserved_pad
        + start_code
        + id_delta
        + id_range_offset
    )
    subtable_len = 6 + len(subtable_body)
    subtable = struct.pack(">HHH", 4, subtable_len, 0) + subtable_body

    # Encoding records: (0, 3) Unicode BMP and (3, 1) Windows Unicode BMP.
    header = struct.pack(">HH", 0, 2)
    enc0 = struct.pack(">HHI", 0, 3, 20)
    enc1 = struct.pack(">HHI", 3, 1, 20)
    return header + enc0 + enc1 + subtable


def build_glyf_and_loca() -> tuple[bytes, bytes]:
    # Glyph 0 (.notdef): empty.
    # Glyph 1 ('A'): solid clockwise rectangle (0,0) -> (0,800) -> (800,800) -> (800,0).
    glyph_header = struct.pack(">hhhhh", 1, 0, 0, 800, 800)
    end_pts = struct.pack(">H", 3)
    instr_len = struct.pack(">H", 0)
    flags = bytes([0x31, 0x11, 0x21, 0x11])
    x_coords = struct.pack(">h", 800)
    y_coords = struct.pack(">hh", 800, -800)
    glyph1 = glyph_header + end_pts + instr_len + flags + x_coords + y_coords
    if len(glyph1) % 2 != 0:
        glyph1 += b"\x00"

    glyf = glyph1
    loca = struct.pack(">HHH", 0, 0, len(glyph1) // 2)
    return glyf, loca


def pack_head(checksum_adjustment: int = 0) -> bytes:
    return struct.pack(
        ">IIIIHHQQhhhhHHhhh",
        0x00010000,  # majorVersion, minorVersion
        0x00010000,  # fontRevision
        checksum_adjustment,
        0x5F0F3CF5,  # magicNumber
        0x0003,  # flags: baseline y=0, lsb x=0
        1000,  # unitsPerEm
        0,  # created
        0,  # modified
        0,  # xMin
        0,  # yMin
        800,  # xMax
        800,  # yMax
        0,  # macStyle
        8,  # lowestRecPPEM
        2,  # fontDirectionHint
        0,  # indexToLocFormat (short offsets)
        0,  # glyphDataFormat
    )


def build_font() -> bytes:
    glyf, loca = build_glyf_and_loca()
    os2 = struct.pack(
        ">HhHHhhhhhhh hhhh h 10s IIII 4s HHH hhh HH II hh HHH",
        4,  # version
        800,  # xAvgCharWidth
        400,  # usWeightClass
        5,  # usWidthClass
        0,  # fsType
        650,  # ySubscriptXSize
        700,  # ySubscriptYSize
        0,  # ySubscriptXOffset
        140,  # ySubscriptYOffset
        650,  # ySuperscriptXSize
        700,  # ySuperscriptYSize
        0,  # ySuperscriptXOffset
        480,  # ySuperscriptYOffset
        50,  # yStrikeoutSize
        250,  # yStrikeoutPosition
        0,  # sFamilyClass
        b"\x00" * 10,  # panose
        1,  # ulUnicodeRange1 (Basic Latin)
        0,  # ulUnicodeRange2
        0,  # ulUnicodeRange3
        0,  # ulUnicodeRange4
        b"KOMA",  # achVendID
        0x0040,  # fsSelection (REGULAR)
        0x0041,  # usFirstCharIndex
        0x0041,  # usLastCharIndex
        900,  # sTypoAscender
        -100,  # sTypoDescender
        0,  # sTypoLineGap
        900,  # usWinAscent
        100,  # usWinDescent
        1,  # ulCodePageRange1 (Latin 1)
        0,  # ulCodePageRange2
        500,  # sxHeight
        800,  # sCapHeight
        0,  # usDefaultChar
        0x0020,  # usBreakChar
        0,  # usMaxContext
    )
    hhea = struct.pack(
        ">IhhhHhhh hhh hhhh hH",
        0x00010000,  # version
        900,  # ascender
        -100,  # descender
        0,  # lineGap
        800,  # advanceWidthMax
        0,  # minLeftSideBearing
        0,  # minRightSideBearing
        800,  # xMaxExtent
        1,  # caretSlopeRise
        0,  # caretSlopeRun
        0,  # caretOffset
        0,
        0,
        0,
        0,
        0,  # metricDataFormat
        2,  # numberOfHMetrics
    )
    hmtx = struct.pack(">HhHh", 500, 0, 800, 0)
    maxp = struct.pack(
        ">IHHHHHHHHHHHHHH",
        0x00010000,
        2,  # numGlyphs
        4,  # maxPoints
        1,  # maxContours
        0,  # maxCompositePoints
        0,  # maxCompositeContours
        2,  # maxZones
        0,  # maxTwilightPoints
        0,  # maxStorage
        0,  # maxFunctionDefs
        0,  # maxInstructionDefs
        0,  # maxStackElements
        0,  # maxSizeOfInstructions
        0,  # maxComponentElements
        0,  # maxComponentDepth
    )
    post = struct.pack(">IihhIIIII", 0x00030000, 0, -100, 50, 0, 0, 0, 0, 0)

    tables = {
        b"OS/2": os2,
        b"cmap": build_cmap_table(),
        b"glyf": glyf,
        b"head": pack_head(0),
        b"hhea": hhea,
        b"hmtx": hmtx,
        b"loca": loca,
        b"maxp": maxp,
        b"name": build_name_table(),
        b"post": post,
    }

    sorted_tags = sorted(tables.keys())
    num_tables = len(sorted_tags)
    search_range = 128  # 16 * 2^floor(log2(10))
    entry_selector = 3
    range_shift = num_tables * 16 - search_range
    offset_table = struct.pack(
        ">IHHHH", 0x00010000, num_tables, search_range, entry_selector, range_shift
    )

    data_offset = 12 + 16 * num_tables
    records = bytearray()
    table_blobs = bytearray()
    head_offset = 0

    for tag in sorted_tags:
        raw = tables[tag]
        if tag == b"head":
            head_offset = data_offset
        padded = pad4(raw)
        records.extend(struct.pack(">4sIII", tag, checksum(raw), data_offset, len(raw)))
        table_blobs.extend(padded)
        data_offset += len(padded)

    font = bytearray(offset_table + records + table_blobs)
    adj = (0xB1B0AFBA - checksum(bytes(font))) & 0xFFFFFFFF
    struct.pack_into(">I", font, head_offset + 8, adj)
    return bytes(font)


def main() -> None:
    out_path = Path(__file__).with_name("KomaTest.ttf")
    out_path.write_bytes(build_font())


if __name__ == "__main__":
    main()
