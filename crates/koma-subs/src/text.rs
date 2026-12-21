//! Subtitle text decoding and encoding detection.
//!
//! **\[Verify\] V-96:** `chardetng` 1.0.0 detects real-world legacy subtitle files
//! (Windows-1252, CP1251, `Shift_JIS`, GBK, Big5) as reliably as the generated multi-sentence test
//! texts; UTF-16 BOM/NUL handling is test-covered. To be resolved on the owner's real subtitle
//! samples.

use crate::ParseError;
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::Encoding;

/// Maximum subtitle input size in bytes (16 MiB), checked before any decoding.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;

/// Number of leading bytes scanned for the NUL pattern of BOM-less UTF-16.
const UTF16_SNIFF_BYTES: usize = 4096;

/// Minimum number of NUL bytes in the scan window before BOM-less UTF-16 is considered.
const UTF16_MIN_NULS: usize = 4;

/// Factor by which one byte parity's NUL count must exceed the other's for BOM-less UTF-16.
const UTF16_PARITY_RATIO: usize = 8;

/// Decodes subtitle text bytes to UTF-8.
///
/// The encoding is detected from a byte-order mark, the NUL pattern of BOM-less UTF-16 in the
/// first 4 KiB, strict UTF-8, or otherwise guessed with `chardetng`. A leading byte-order mark is
/// removed. Malformed sequences are replaced with U+FFFD.
///
/// # Errors
///
/// Returns [`ParseError::TooLarge`] when `bytes` is longer than [`MAX_TEXT_BYTES`].
pub fn decode(bytes: &[u8]) -> Result<String, ParseError> {
    let encoding = detect(bytes)?;
    let (decoded, _had_errors) = encoding.decode_with_bom_removal(bytes);
    Ok(decoded.into_owned())
}

fn detect(bytes: &[u8]) -> Result<&'static Encoding, ParseError> {
    if bytes.len() > MAX_TEXT_BYTES {
        return Err(ParseError::TooLarge);
    }
    if let Some((encoding, _)) = Encoding::for_bom(bytes) {
        return Ok(encoding);
    }
    if let Some(encoding) = bomless_utf16(bytes) {
        return Ok(encoding);
    }
    if std::str::from_utf8(bytes).is_ok() {
        return Ok(encoding_rs::UTF_8);
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    let _ = detector.feed(bytes, true);
    Ok(detector.guess(None, Utf8Detection::Allow))
}

fn bomless_utf16(bytes: &[u8]) -> Option<&'static Encoding> {
    let window = &bytes[..bytes.len().min(UTF16_SNIFF_BYTES)];
    let mut even_nuls = 0_usize;
    let mut odd_nuls = 0_usize;
    for (offset, &byte) in window.iter().enumerate() {
        if byte == 0 {
            if offset % 2 == 0 {
                even_nuls += 1;
            } else {
                odd_nuls += 1;
            }
        }
    }
    if even_nuls + odd_nuls < UTF16_MIN_NULS {
        return None;
    }
    if even_nuls > odd_nuls * UTF16_PARITY_RATIO {
        Some(encoding_rs::UTF_16BE)
    } else if odd_nuls > even_nuls * UTF16_PARITY_RATIO {
        Some(encoding_rs::UTF_16LE)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_TEXT_BYTES, decode, detect};
    use crate::ParseError;
    use encoding_rs::{BIG5, GBK, SHIFT_JIS, WINDOWS_1251, WINDOWS_1252};
    use std::fmt::Write as _;

    fn utf16_bytes(text: &str, little_endian: bool, bom: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        if bom {
            if little_endian {
                bytes.extend_from_slice(&[0xFF, 0xFE]);
            } else {
                bytes.extend_from_slice(&[0xFE, 0xFF]);
            }
        }
        for unit in text.encode_utf16() {
            let pair = if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
        bytes
    }

    fn bytes_with_nuls(length: usize, offsets: &[usize]) -> Vec<u8> {
        let mut bytes = vec![b'a'; length];
        for &offset in offsets {
            bytes[offset] = 0;
        }
        bytes
    }

    /// Builds a synthetic SRT-shaped sample with CRLF line endings from the given cue texts.
    fn legacy_sample(cue_lines: &[&str]) -> String {
        let mut sample = String::new();
        for (index, line) in cue_lines.iter().enumerate() {
            let number = index + 1;
            let start = index + 1;
            let end = index + 2;
            write!(
                sample,
                "{number}\r\n00:00:{start:02},000 --> 00:00:{end:02},000\r\n{line}\r\n\r\n"
            )
            .unwrap();
        }
        sample
    }

    fn non_ascii_count(text: &str) -> usize {
        text.chars()
            .filter(|character| !character.is_ascii())
            .count()
    }

    fn windows_1252_sample() -> String {
        legacy_sample(&[
            "La lanterne éclaire déjà l'étroite rue mouillée près de l'hôtel où résonne une chanson.",
            "Le café du coin prépare des crêpes sucrées quand la pluie crépite sur les vitres.",
            "Une lettre écrite à la hâte reste posée près de la fenêtre entrouverte.",
            "La chanson s'élève dans la nuit d'été et réchauffe les cœurs fatigués.",
            "L'éclat doré de la lampe éclaire les marches humides et les vieux carreaux.",
            "Après l'averse, l'air frais parfume déjà la ruelle où résonnent nos pas.",
            "Écoute la mélodie légère qui traverse la place déserte et les jardins.",
            "Il écrit une histoire drôle où chaque personnage préfère les soirées d'automne.",
            "La fenêtre reflète les lueurs roses du crépuscule sur le papier glacé.",
            "Près du pont, un musicien répète une chanson triste pour les passants émus.",
            "Déjà l'aube éclaire la ville endormie et les toits brillants de rosée.",
            "Élise préfère écouter l'écho des cloches près du théâtre après l'orage.",
        ])
    }

    fn cp1251_sample() -> String {
        legacy_sample(&[
            "Привет, мир! Это проверка кодировки русского текста.",
            "Утренний свет падает на мокрую улицу и освещает старый фонарь.",
            "Письмо лежало на столе рядом с окном и тихо шелестело.",
            "Песня звучала вдалеке, когда прохожие возвращались домой.",
            "После дождя воздух стал свежим, а дорога заблестела.",
            "Маленькая лодка медленно плыла по спокойной реке к мосту.",
            "В комнате горела лампа, и тени двигались по стенам.",
            "Дети слушали сказку о далёкой стране и добром путешественнике.",
            "Осенние листья кружились над площадью перед старым театром.",
            "За окном шумел ветер, но в доме было тепло и уютно.",
            "Утром на рынке было много свежих овощей и фруктов.",
            "Мы гуляли по парку и любовались весенними цветами.",
            "Старые часы на башне пробили три раза над тихой площадью.",
        ])
    }

    fn shift_jis_sample() -> String {
        legacy_sample(&[
            "こんにちは、世界。文字コードの確認です。今日はいい天気ですね。",
            "雨の降る静かな通りで、古い提灯がやわらかく光っています。",
            "手紙は窓のそばの机の上に置かれたままでした。",
            "遠くから聞こえる歌が、夕暮れの町にゆっくりと響きます。",
            "雨上がりの空気はとても澄んでいて、道も光って見えます。",
            "小さな舟が静かな川をゆっくり進み、橋の下を通りました。",
            "部屋の明かりがついて、壁に長い影が揺れています。",
            "子どもたちは遠い国のおとぎ話を楽しそうに聞いていました。",
            "秋の落ち葉が、古い劇場の前の広場で舞っていました。",
            "窓の外では風が吹いていましたが、家の中は暖かでした。",
            "朝の市場では新鮮な野菜と果物がたくさん並んでいました。",
            "友だちと一緒に公園を歩きながら、春の花を眺めました。",
            "古い時計台の鐘が、静かな町に三度響きました。",
        ])
    }

    fn gbk_sample() -> String {
        legacy_sample(&[
            "你好，世界。这是编码检测测试。今天的天气真不错，阳光也很温暖。",
            "下雨的安静街道上，一盏旧灯笼发出柔和的光，照亮了门前的小路。",
            "那封信还放在窗边的桌子上，没有人去动它，纸页已经有些发黄。",
            "远处传来的歌声在黄昏的小镇里慢慢回荡，让路上的行人停下了脚步。",
            "雨后的空气非常清新，路面也闪闪发亮，远处的山显得格外清楚。",
            "一只小船沿着平静的河流缓缓前行，从古老的石桥下面轻轻穿过。",
            "房间里的灯亮着，长长的影子在墙上轻轻摇晃，窗外下着细雨。",
            "孩子们高兴地听着关于远方国度的童话故事，脸上带着安静的笑容。",
            "秋天的落叶在旧剧院前的广场上随风飞舞，铺满了长长的石阶。",
            "窗外刮着风，但是屋子里却十分温暖舒适，桌上的茶水还冒着热气。",
            "清晨的市场里摆满了新鲜的蔬菜和水果，人们忙着挑选。",
            "我和朋友一起在公园散步，欣赏着春天开满枝头的花朵。",
            "古老的钟楼敲了三下，钟声在安静的小镇上空慢慢散开。",
        ])
    }

    fn big5_sample() -> String {
        legacy_sample(&[
            "你好，世界。這是編碼檢測測試。今天的天氣真不錯，陽光也很溫暖。",
            "下雨的安靜街道上，一盞舊燈籠發出柔和的光，照亮了門前的小路。",
            "那封信還放在窗邊的桌子上，沒有人去動它，紙頁已經有些發黃。",
            "遠處傳來的歌聲在黃昏的小鎮裡慢慢迴響，讓路上的行人停下了腳步。",
            "雨後的空氣非常清新，路面也閃閃發亮，遠處的山顯得格外清楚。",
            "一隻小船沿著平靜的河流緩緩前行，從古老的石橋下面輕輕穿過。",
            "房間裡的燈亮著，長長的影子在牆上輕輕搖晃，窗外下著細雨。",
            "孩子們高興地聽著關於遠方國度的童話故事，臉上帶著安靜的笑容。",
            "秋天的落葉在舊劇院前的廣場上隨風飛舞，鋪滿了長長的石階。",
            "窗外吹著風，但是屋子裡卻十分溫暖舒適，桌上的茶水還冒著熱氣。",
            "清晨的市場裡擺滿了新鮮的蔬菜和水果，人們忙著挑選。",
            "我和朋友一起在公園散步，欣賞著春天開滿枝頭的花朵。",
            "古老的鐘樓敲了三下，鐘聲在安靜的小鎮上空慢慢散開。",
        ])
    }

    #[test]
    fn utf8_and_utf8_bom_decode_without_the_bom() {
        let plain = "Plain ASCII\nand café — 日本語 🎬";
        assert_eq!(detect(plain.as_bytes()).unwrap().name(), "UTF-8");
        assert_eq!(decode(plain.as_bytes()).unwrap(), plain);

        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(plain.as_bytes());
        assert_eq!(detect(&with_bom).unwrap().name(), "UTF-8");
        assert_eq!(decode(&with_bom).unwrap(), plain);

        let mixed = "A\r\nB\té\r\n\u{feff}tail";
        let mut mixed_bom = vec![0xEF, 0xBB, 0xBF];
        mixed_bom.extend_from_slice(mixed.as_bytes());
        assert_eq!(detect(&mixed_bom).unwrap().name(), "UTF-8");
        assert_eq!(decode(&mixed_bom).unwrap(), mixed);
    }

    #[test]
    fn utf16_boms_decode_and_preserve_other_text() {
        let expected = "First line\r\nSecond line: café 你好\u{feff}";
        for (little_endian, name) in [(true, "UTF-16LE"), (false, "UTF-16BE")] {
            let bytes = utf16_bytes(expected, little_endian, true);
            assert_eq!(detect(&bytes).unwrap().name(), name);
            assert_eq!(decode(&bytes).unwrap(), expected);
        }

        let cjk = "你好世界。這是編碼測試。\u{feff}";
        for (little_endian, name) in [(true, "UTF-16LE"), (false, "UTF-16BE")] {
            let bytes = utf16_bytes(cjk, little_endian, true);
            assert_eq!(detect(&bytes).unwrap().name(), name);
            assert_eq!(decode(&bytes).unwrap(), cjk);
        }
    }

    #[test]
    fn bomless_utf16_uses_the_nul_pattern_only_in_the_first_4_kib() {
        let expected = "Hello, world!\r\nSecond line of a subtitle file\r\n";
        for (little_endian, name) in [(true, "UTF-16LE"), (false, "UTF-16BE")] {
            let bytes = utf16_bytes(expected, little_endian, false);
            assert_eq!(detect(&bytes).unwrap().name(), name);
            assert_eq!(decode(&bytes).unwrap(), expected);
        }

        let mut le_with_tail = utf16_bytes(&"a".repeat(2048), true, false);
        assert_eq!(le_with_tail.len(), 4096);
        le_with_tail.extend([0_u8, b'a'].repeat(100_000));
        assert_eq!(detect(&le_with_tail).unwrap().name(), "UTF-16LE");

        let mut be_with_tail = utf16_bytes(&"a".repeat(2048), false, false);
        assert_eq!(be_with_tail.len(), 4096);
        be_with_tail.extend([b'a', 0_u8].repeat(100_000));
        assert_eq!(detect(&be_with_tail).unwrap().name(), "UTF-16BE");
    }

    #[test]
    fn nul_parity_threshold_boundaries() {
        let three = bytes_with_nuls(6, &[0, 2, 4]);
        assert_eq!(detect(&three).unwrap().name(), "UTF-8");

        let four_even = bytes_with_nuls(8, &[0, 2, 4, 6]);
        assert_eq!(detect(&four_even).unwrap().name(), "UTF-16BE");
        let four_odd = bytes_with_nuls(8, &[1, 3, 5, 7]);
        assert_eq!(detect(&four_odd).unwrap().name(), "UTF-16LE");

        let exact_even = bytes_with_nuls(20, &[0, 2, 4, 6, 8, 10, 12, 14, 19]);
        assert_eq!(detect(&exact_even).unwrap().name(), "UTF-8");
        let exact_odd = bytes_with_nuls(20, &[1, 3, 5, 7, 9, 11, 13, 15, 18]);
        assert_eq!(detect(&exact_odd).unwrap().name(), "UTF-8");

        let nine_even = bytes_with_nuls(20, &[0, 2, 4, 6, 8, 10, 12, 14, 16, 19]);
        assert_eq!(detect(&nine_even).unwrap().name(), "UTF-16BE");
        let nine_odd = bytes_with_nuls(20, &[1, 3, 5, 7, 9, 11, 13, 15, 17, 18]);
        assert_eq!(detect(&nine_odd).unwrap().name(), "UTF-16LE");

        let below_even = bytes_with_nuls(12, &[0, 2, 4, 6, 11]);
        assert_eq!(detect(&below_even).unwrap().name(), "UTF-8");
        let below_odd = bytes_with_nuls(12, &[1, 3, 5, 7, 10]);
        assert_eq!(detect(&below_odd).unwrap().name(), "UTF-8");

        let at_4095 = bytes_with_nuls(4096, &[1, 3, 5, 4095]);
        assert_eq!(detect(&at_4095).unwrap().name(), "UTF-16LE");
        let past_4096 = bytes_with_nuls(4097, &[0, 2, 4, 4096]);
        assert_eq!(detect(&past_4096).unwrap().name(), "UTF-8");
    }

    #[test]
    fn utf8_with_a_null_byte_stays_utf8() {
        let text = "plain\0text with one null";
        let bytes = text.as_bytes();
        assert_eq!(detect(bytes).unwrap().name(), "UTF-8");
        assert_eq!(decode(bytes).unwrap(), text);
    }

    #[test]
    fn legacy_encodings_are_guessed_and_decoded() {
        let windows_1252 = windows_1252_sample();
        let cp1251 = cp1251_sample();
        let shift_jis = shift_jis_sample();
        let gbk = gbk_sample();
        let big5 = big5_sample();

        let accented = windows_1252
            .chars()
            .filter(|character| character.is_alphabetic() && !character.is_ascii())
            .count();
        assert!(accented >= 60);
        assert!(windows_1252.matches("\r\n\r\n").count() >= 8);
        for sample in [&cp1251, &shift_jis, &gbk, &big5] {
            assert!(non_ascii_count(sample) >= 300);
            assert!(sample.matches("\r\n\r\n").count() >= 5);
        }

        let samples = [
            (WINDOWS_1252, "windows-1252", windows_1252),
            (WINDOWS_1251, "windows-1251", cp1251),
            (SHIFT_JIS, "Shift_JIS", shift_jis),
            (GBK, "GBK", gbk),
            (BIG5, "Big5", big5),
        ];
        for (encoding, expected_name, expected) in samples {
            let (bytes, _, had_errors) = encoding.encode(&expected);
            assert!(!had_errors, "sample must encode as {expected_name}");
            assert_eq!(detect(bytes.as_ref()).unwrap().name(), expected_name);
            assert_eq!(decode(bytes.as_ref()).unwrap(), expected);
        }
    }

    #[test]
    fn input_over_16_mib_is_refused_before_decoding() {
        assert_eq!(MAX_TEXT_BYTES, 16 * 1024 * 1024);
        let oversized = vec![0_u8; MAX_TEXT_BYTES + 1];
        assert_eq!(decode(&oversized), Err(ParseError::TooLarge));

        let at_limit = vec![b'a'; MAX_TEXT_BYTES];
        let decoded = decode(&at_limit).unwrap();
        assert_eq!(decoded.len(), MAX_TEXT_BYTES);
        assert!(decoded.bytes().all(|byte| byte == b'a'));
    }

    #[test]
    fn malformed_utf16_decodes_with_replacement_without_panicking() {
        let odd_length = vec![b'a', 0, b'b', 0, b'c', 0, b'd', 0, b'e'];
        assert_eq!(detect(&odd_length).unwrap().name(), "UTF-16LE");
        assert_eq!(decode(&odd_length).unwrap(), "abcd\u{fffd}");

        let mut lone_surrogate = Vec::new();
        for unit in "abcdefgh".encode_utf16() {
            lone_surrogate.extend_from_slice(&unit.to_le_bytes());
        }
        lone_surrogate.extend_from_slice(&0xD801_u16.to_le_bytes());
        assert_eq!(detect(&lone_surrogate).unwrap().name(), "UTF-16LE");
        assert_eq!(decode(&lone_surrogate).unwrap(), "abcdefgh\u{fffd}");
    }
}
