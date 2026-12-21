//! TTML subtitle parsing.

use crate::ParseError;
use crate::cue::{
    Align, Colour, Cue, MAX_CUE_TEXT_BYTES, Percent, Placement, Span, SpanStyle, VerticalAnchor,
    push_break, push_text, sort_cues, trim_breaks,
};
use koma_core::MediaTime;
use roxmltree::{Document, Error as XmlError, Node, ParsingOptions};
use std::collections::HashMap;

/// Maximum number of XML nodes accepted in a TTML document.
pub const MAX_NODES: u32 = 100_000;

/// Maximum element nesting depth accepted in a TTML document, with the root element at depth 1.
pub const MAX_DEPTH: usize = 64;

/// Maximum number of attributes accepted on a single XML element.
///
/// This is enforced by a linear pre-scan before `roxmltree` runs because roxmltree 0.21.3 checks
/// duplicate attributes pairwise: 65,535 attributes on one element took 3.7 s (measured
/// 2026-12-21).
pub const MAX_ATTRIBUTES: usize = 256;

const MAX_STYLE_DEPTH: usize = 8;

const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// Parses a TTML subtitle document into cues sorted by start time.
///
/// The parser accepts TTML clock, frame-clock, offset and tick time expressions, nested temporal
/// containers, style references, inline styles and region placement. A missing `tts:extent` on a
/// region is treated as zero height and width (a deliberate simplification). Whitespace collapses
/// under `xml:space="default"` and is preserved under `xml:space="preserve"`.
///
/// Styling properties (`tts:fontStyle`, `tts:fontWeight`, `tts:textDecoration`, `tts:color` and
/// `tts:textAlign`) resolve inline attributes before referenced styles, referenced styles before
/// inherited styling from ancestors, and content styling before the associated region's styling;
/// region inline attributes override styles referenced by the region. Style reference chains are
/// followed at most eight definitions deep, and reference cycles are ignored. When both `end` and
/// `dur` are present the earlier bound applies. A region's text alignment sets the cue position
/// within the region's box, so an alignment override on a paragraph moves the position to that
/// edge or centre of the region. Regions without percent geometry (a missing or non-percent
/// `tts:origin`, or a non-percent `tts:extent`) are ignored for placement, so their cues keep no
/// `line` or `position`, while their styles and text alignment still apply.
///
/// `DOCTYPE` declarations and documents exceeding [`MAX_NODES`] nodes, [`MAX_DEPTH`] element
/// levels or [`MAX_ATTRIBUTES`] attributes on one element are refused. Invalid time expressions
/// skip the affected element with its subtree; a cue without a resolvable positive duration is
/// skipped.
///
/// # Errors
///
/// Returns [`ParseError::XmlLimit`] for a DTD, too many nodes or excessive nesting,
/// [`ParseError::InvalidXml`] for malformed XML, an element with more than [`MAX_ATTRIBUTES`]
/// attributes, [`ParseError::InvalidTime`] with the first bad line when no valid cue survives but
/// at least one timed element was invalid, or an empty list for a valid document without cues.
pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError> {
    check_attribute_count(input)?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        entity_resolver: None,
    };
    let document = Document::parse_with_options(input, options).map_err(|error| match error {
        XmlError::DtdDetected | XmlError::NodesLimitReached => ParseError::XmlLimit,
        _ => ParseError::InvalidXml,
    })?;
    let root = document.root_element();
    check_depth(root)?;
    let mut parser = Parser::new(root);
    parser.visit_root(root);
    parser.finish()
}

fn check_attribute_count(input: &str) -> Result<(), ParseError> {
    let mut rest = input;
    while let Some(index) = rest.find('<') {
        rest = &rest[index..];
        if let Some(after_open) = rest.strip_prefix("<!--") {
            let Some((_, after_comment)) = after_open.split_once("-->") else {
                break;
            };
            rest = after_comment;
        } else if let Some(after_open) = rest.strip_prefix("<![CDATA[") {
            let Some((_, after_cdata)) = after_open.split_once("]]>") else {
                break;
            };
            rest = after_cdata;
        } else if let Some(after_open) = rest.strip_prefix("<?") {
            let Some((_, after_pi)) = after_open.split_once("?>") else {
                break;
            };
            rest = after_pi;
        } else if rest.starts_with("<!") {
            break;
        } else {
            let Some(after_tag) = scan_start_tag(&rest[1..])? else {
                break;
            };
            rest = after_tag;
        }
    }
    Ok(())
}

fn scan_start_tag(after_open: &str) -> Result<Option<&str>, ParseError> {
    let mut quote = None;
    let mut attributes = 0;
    for (index, byte) in after_open.bytes().enumerate() {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'=' => {
                    attributes += 1;
                    if attributes > MAX_ATTRIBUTES {
                        return Err(ParseError::InvalidXml);
                    }
                }
                b'>' => return Ok(Some(&after_open[index..])),
                _ => {}
            },
        }
    }
    Ok(None)
}

fn check_depth(root: Node<'_, '_>) -> Result<(), ParseError> {
    let mut stack = vec![(root, 1_usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(ParseError::XmlLimit);
        }
        for child in node.children() {
            if child.is_element() {
                stack.push((child, depth + 1));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TimeParams {
    frame_rate: Option<i128>,
    frame_rate_declared: bool,
    multiplier: Option<(i128, i128)>,
    sub_frame_rate: Option<i128>,
    tick_rate: Option<i128>,
    tick_rate_invalid: bool,
}

fn parse_time_params(root: Node<'_, '_>) -> TimeParams {
    let frame_rate_attr = root.attribute("frameRate");
    let frame_rate_declared = frame_rate_attr.is_some();
    let frame_rate = match frame_rate_attr {
        Some(text) => parse_positive_integer(text),
        None => Some(30),
    };
    let multiplier = match root.attribute("frameRateMultiplier") {
        Some(text) => parse_multiplier(text),
        None => Some((1, 1)),
    };
    let sub_frame_rate = match root.attribute("subFrameRate") {
        Some(text) => parse_positive_integer(text),
        None => Some(1),
    };
    let tick_rate_attr = root.attribute("tickRate");
    let tick_rate = tick_rate_attr.and_then(parse_positive_integer);
    let tick_rate_invalid = tick_rate_attr.is_some() && tick_rate.is_none();
    TimeParams {
        frame_rate,
        frame_rate_declared,
        multiplier,
        sub_frame_rate,
        tick_rate,
        tick_rate_invalid,
    }
}

fn parse_positive_integer(text: &str) -> Option<i128> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = text.parse::<i128>().ok()?;
    (value > 0).then_some(value)
}

fn parse_multiplier(text: &str) -> Option<(i128, i128)> {
    let mut parts = text.split_whitespace();
    let numerator = parse_positive_integer(parts.next()?)?;
    let denominator = parse_positive_integer(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((numerator, denominator))
}

fn parse_digits(text: &str) -> Option<i128> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<i128>().ok()
}

fn parse_fraction_digits(text: &str) -> Option<(i128, i128)> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = text.parse::<i128>().ok()?;
    let mut scale: i128 = 1;
    for _ in text.bytes() {
        scale = scale.checked_mul(10)?;
    }
    Some((value, scale))
}

fn parse_decimal(text: &str) -> Option<(i128, i128)> {
    let (whole_text, fraction_text) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    let whole = parse_digits(whole_text)?;
    match fraction_text {
        Some(fraction) => {
            let (fraction_value, scale) = parse_fraction_digits(fraction)?;
            let value = whole.checked_mul(scale)?.checked_add(fraction_value)?;
            Some((value, scale))
        }
        None => Some((whole, 1)),
    }
}

fn seconds_to_media_time(numerator: i128, denominator: i128) -> Option<MediaTime> {
    let scaled = numerator.checked_mul(NANOS_PER_SECOND)?;
    let quotient = scaled / denominator;
    let remainder = scaled % denominator;
    let rounded = if remainder >= denominator - remainder {
        quotient + 1
    } else {
        quotient
    };
    i64::try_from(rounded).ok().map(MediaTime::from_nanos)
}

fn parse_time_expression(text: &str, params: &TimeParams) -> Option<MediaTime> {
    let text = text.trim();
    if text.contains(':') {
        parse_clock_time(text, params)
    } else {
        parse_offset_time(text, params)
    }
}

fn parse_hours(text: &str) -> Option<i128> {
    if text.len() < 2 {
        return None;
    }
    parse_digits(text)
}

fn parse_two_digits(text: &str) -> Option<i128> {
    let bytes = text.as_bytes();
    if bytes.len() != 2 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(i128::from(bytes[0] - b'0') * 10 + i128::from(bytes[1] - b'0'))
}

fn parse_clock_field(text: &str) -> Option<i128> {
    let value = parse_two_digits(text)?;
    if value > 59 { None } else { Some(value) }
}

fn clock_base_seconds(hours: i128, minutes: i128, seconds: i128) -> Option<i128> {
    hours.checked_mul(3600)?.checked_add(minutes * 60 + seconds)
}

fn parse_clock_time(text: &str, params: &TimeParams) -> Option<MediaTime> {
    let parts: Vec<&str> = text.splitn(5, ':').collect();
    match parts.as_slice() {
        [hours_text, minutes_text, seconds_text] => {
            let hours = parse_hours(hours_text)?;
            let minutes = parse_clock_field(minutes_text)?;
            let (seconds_text, fraction_text) = match seconds_text.split_once('.') {
                Some((seconds, fraction)) => (seconds, Some(fraction)),
                None => (*seconds_text, None),
            };
            let seconds = parse_clock_field(seconds_text)?;
            let base = clock_base_seconds(hours, minutes, seconds)?;
            match fraction_text {
                Some(fraction) => {
                    if fraction.len() > 9 {
                        return None;
                    }
                    let (fraction_value, scale) = parse_fraction_digits(fraction)?;
                    let numerator = base.checked_mul(scale)?.checked_add(fraction_value)?;
                    seconds_to_media_time(numerator, scale)
                }
                None => seconds_to_media_time(base, 1),
            }
        }
        [hours_text, minutes_text, seconds_text, frame_text] => {
            let hours = parse_hours(hours_text)?;
            let minutes = parse_clock_field(minutes_text)?;
            let seconds = parse_clock_field(seconds_text)?;
            let frames = parse_two_digits(frame_text)?;
            let frame_rate = params.frame_rate?;
            let (multiplier_num, multiplier_den) = params.multiplier?;
            if frames >= frame_rate {
                return None;
            }
            let base = clock_base_seconds(hours, minutes, seconds)?;
            let denominator = frame_rate.checked_mul(multiplier_num)?;
            let numerator = base
                .checked_mul(denominator)?
                .checked_add(frames.checked_mul(multiplier_den)?)?;
            seconds_to_media_time(numerator, denominator)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Hours,
    Minutes,
    Seconds,
    Milliseconds,
    Frames,
    Ticks,
}

fn split_offset_unit(text: &str) -> Option<(&str, Unit)> {
    if let Some(number) = text.strip_suffix("ms") {
        return Some((number, Unit::Milliseconds));
    }
    let unit = text.chars().next_back()?;
    let number = &text[..text.len() - unit.len_utf8()];
    let unit = match unit {
        'h' => Unit::Hours,
        'm' => Unit::Minutes,
        's' => Unit::Seconds,
        'f' => Unit::Frames,
        't' => Unit::Ticks,
        _ => return None,
    };
    Some((number, unit))
}

fn parse_offset_time(text: &str, params: &TimeParams) -> Option<MediaTime> {
    let (number, unit) = split_offset_unit(text)?;
    let (value, denominator) = parse_decimal(number)?;
    match unit {
        Unit::Hours => seconds_to_media_time(value.checked_mul(3600)?, denominator),
        Unit::Minutes => seconds_to_media_time(value.checked_mul(60)?, denominator),
        Unit::Seconds => seconds_to_media_time(value, denominator),
        Unit::Milliseconds => seconds_to_media_time(value, denominator.checked_mul(1000)?),
        Unit::Frames => {
            let frame_rate = params.frame_rate?;
            let (multiplier_num, multiplier_den) = params.multiplier?;
            let seconds_numerator = value.checked_mul(multiplier_den)?;
            let seconds_denominator = denominator
                .checked_mul(frame_rate)?
                .checked_mul(multiplier_num)?;
            seconds_to_media_time(seconds_numerator, seconds_denominator)
        }
        Unit::Ticks => parse_tick_offset(value, denominator, params),
    }
}

fn parse_tick_offset(value: i128, denominator: i128, params: &TimeParams) -> Option<MediaTime> {
    if params.tick_rate_invalid {
        return None;
    }
    if let Some(tick_rate) = params.tick_rate {
        return seconds_to_media_time(value, denominator.checked_mul(tick_rate)?);
    }
    if !params.frame_rate_declared {
        return seconds_to_media_time(value, denominator);
    }
    let frame_rate = params.frame_rate?;
    let (multiplier_num, multiplier_den) = params.multiplier?;
    let sub_frame_rate = params.sub_frame_rate?;
    let seconds_numerator = value.checked_mul(multiplier_den)?;
    let seconds_denominator = denominator
        .checked_mul(frame_rate)?
        .checked_mul(multiplier_num)?
        .checked_mul(sub_frame_rate)?;
    seconds_to_media_time(seconds_numerator, seconds_denominator)
}

fn parse_percent(text: &str) -> Option<Percent> {
    let number = text.strip_suffix('%')?;
    let (whole_text, fraction_text) = match number.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (number, None),
    };
    if whole_text.is_empty() || !whole_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let whole = whole_text.parse::<u16>().ok()?;
    if whole > 100 {
        return None;
    }
    let fraction = match fraction_text {
        Some(fraction) => {
            if fraction.is_empty()
                || fraction.len() > 2
                || !fraction.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            let bytes = fraction.as_bytes();
            if bytes.len() == 1 {
                u16::from(bytes[0] - b'0') * 10
            } else {
                u16::from(bytes[0] - b'0') * 10 + u16::from(bytes[1] - b'0')
            }
        }
        None => 0,
    };
    Percent::from_hundredths(whole * 100 + fraction)
}

fn parse_percent_pair(text: &str) -> Option<(Percent, Percent)> {
    let mut parts = text.split_whitespace();
    let first = parse_percent(parts.next()?)?;
    let second = parse_percent(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((first, second))
}

fn parse_align(value: &str) -> Option<Align> {
    if value.eq_ignore_ascii_case("start") || value.eq_ignore_ascii_case("left") {
        Some(Align::Start)
    } else if value.eq_ignore_ascii_case("center") {
        Some(Align::Center)
    } else if value.eq_ignore_ascii_case("end") || value.eq_ignore_ascii_case("right") {
        Some(Align::End)
    } else {
        None
    }
}

fn parse_font_style(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("italic") || value.eq_ignore_ascii_case("oblique") {
        Some(true)
    } else if value.eq_ignore_ascii_case("normal") {
        Some(false)
    } else {
        None
    }
}

fn parse_font_weight(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("bold") {
        Some(true)
    } else if value.eq_ignore_ascii_case("normal") {
        Some(false)
    } else {
        None
    }
}

fn parse_text_decoration(value: &str) -> Option<bool> {
    let mut underline = None;
    for token in value.split_whitespace() {
        if token.eq_ignore_ascii_case("underline") {
            underline = Some(true);
        } else if token.eq_ignore_ascii_case("none") || token.eq_ignore_ascii_case("noUnderline") {
            underline = Some(false);
        }
    }
    underline
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct StyleOverrides {
    italic: Option<bool>,
    bold: Option<bool>,
    underline: Option<bool>,
    colour: Option<Colour>,
    align: Option<Align>,
}

impl StyleOverrides {
    fn apply(self, base: SpanStyle) -> SpanStyle {
        SpanStyle {
            italic: self.italic.unwrap_or(base.italic),
            bold: self.bold.unwrap_or(base.bold),
            underline: self.underline.unwrap_or(base.underline),
            colour: self.colour.or(base.colour),
        }
    }

    fn combine(self, lower: Self) -> Self {
        Self {
            italic: self.italic.or(lower.italic),
            bold: self.bold.or(lower.bold),
            underline: self.underline.or(lower.underline),
            colour: self.colour.or(lower.colour),
            align: self.align.or(lower.align),
        }
    }
}

fn parse_style_overrides(node: Node<'_, '_>) -> StyleOverrides {
    StyleOverrides {
        italic: node.attribute("fontStyle").and_then(parse_font_style),
        bold: node.attribute("fontWeight").and_then(parse_font_weight),
        underline: node
            .attribute("textDecoration")
            .and_then(parse_text_decoration),
        colour: node.attribute("color").and_then(Colour::parse_css),
        align: node.attribute("textAlign").and_then(parse_align),
    }
}

fn apply_overrides(node: Node<'_, '_>, styles: &HashMap<String, StyleOverrides>) -> StyleOverrides {
    let mut overrides = StyleOverrides::default();
    if let Some(references) = node.attribute("style") {
        for reference in references.split_whitespace() {
            if let Some(style) = styles.get(reference) {
                overrides = style.combine(overrides);
            }
        }
    }
    parse_style_overrides(node).combine(overrides)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RegionGeometry {
    line: Percent,
    anchor: VerticalAnchor,
    start: Percent,
    center: Percent,
    end: Percent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    geometry: Option<RegionGeometry>,
    style: StyleOverrides,
}

fn parse_region_geometry(node: Node<'_, '_>) -> Option<RegionGeometry> {
    let origin_text = node.attribute("origin")?;
    let (left, top) = parse_percent_pair(origin_text)?;
    let origin_x = left.hundredths();
    let origin_y = top.hundredths();
    let (extent_width, extent_height) = match node.attribute("extent") {
        Some(text) => {
            let (width, height) = parse_percent_pair(text)?;
            (width.hundredths(), height.hundredths())
        }
        None => (0, 0),
    };
    let (anchor, line_raw) = match node.attribute("displayAlign") {
        Some(value) if value.eq_ignore_ascii_case("after") => {
            (VerticalAnchor::Bottom, origin_y + extent_height)
        }
        Some(value) if value.eq_ignore_ascii_case("center") => {
            (VerticalAnchor::Center, origin_y + extent_height.div_ceil(2))
        }
        _ => (VerticalAnchor::Top, origin_y),
    };
    // `10_000` is always a valid percent; `left` is a never-used fallback placeholder.
    let full = Percent::from_hundredths(10_000).unwrap_or(left);
    let line = Percent::from_hundredths(line_raw).unwrap_or(full);
    let center = Percent::from_hundredths(origin_x + extent_width.div_ceil(2)).unwrap_or(full);
    let end = Percent::from_hundredths(origin_x + extent_width).unwrap_or(full);
    Some(RegionGeometry {
        line,
        anchor,
        start: left,
        center,
        end,
    })
}

fn parse_region(node: Node<'_, '_>, styles: &HashMap<String, StyleOverrides>) -> Region {
    Region {
        geometry: parse_region_geometry(node),
        style: apply_overrides(node, styles),
    }
}

fn collect_head(root: Node<'_, '_>) -> (HashMap<String, StyleOverrides>, HashMap<String, Region>) {
    let mut style_nodes: Vec<(String, Node<'_, '_>)> = Vec::new();
    let mut region_nodes: Vec<(String, Node<'_, '_>)> = Vec::new();
    for head in root
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "head")
    {
        for definition in head.descendants().filter(Node::is_element) {
            match definition.tag_name().name() {
                "style" => {
                    if let Some(id) = definition.attribute("id") {
                        style_nodes.push((id.to_owned(), definition));
                    }
                }
                "region" => {
                    if let Some(id) = definition.attribute("id") {
                        region_nodes.push((id.to_owned(), definition));
                    }
                }
                _ => {}
            }
        }
    }
    let index_by_id: HashMap<&str, usize> = style_nodes
        .iter()
        .enumerate()
        .map(|(index, (id, _))| (id.as_str(), index))
        .collect();
    let own: Vec<StyleOverrides> = style_nodes
        .iter()
        .map(|(_, node)| parse_style_overrides(*node))
        .collect();
    let refs: Vec<Vec<usize>> = style_nodes
        .iter()
        .map(|(_, node)| {
            let mut resolved_refs = Vec::new();
            if let Some(references) = node.attribute("style") {
                for reference in references.split_whitespace() {
                    if let Some(&target) = index_by_id.get(reference) {
                        resolved_refs.push(target);
                    }
                }
            }
            resolved_refs
        })
        .collect();
    let mut current = own.clone();
    for _ in 1..MAX_STYLE_DEPTH {
        let mut next = Vec::with_capacity(own.len());
        for (index, style_refs) in refs.iter().enumerate() {
            let mut inherited = StyleOverrides::default();
            for &target in style_refs {
                inherited = current[target].combine(inherited);
            }
            next.push(own[index].combine(inherited));
        }
        current = next;
    }
    let mut styles = HashMap::with_capacity(style_nodes.len());
    for ((id, _), resolved) in style_nodes.iter().zip(current) {
        styles.insert(id.clone(), resolved);
    }
    let mut regions = HashMap::with_capacity(region_nodes.len());
    for (id, node) in region_nodes {
        regions.insert(id, parse_region(node, &styles));
    }
    (styles, regions)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpaceMode {
    Default,
    Preserve,
}

fn apply_space(node: Node<'_, '_>, inherited: SpaceMode) -> SpaceMode {
    match node.attribute("space") {
        Some("preserve") => SpaceMode::Preserve,
        Some("default") => SpaceMode::Default,
        _ => inherited,
    }
}

fn is_xml_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r')
}

struct CueText {
    spans: Vec<Span>,
    bytes: usize,
    full: bool,
    pending_style: Option<SpanStyle>,
    at_boundary: bool,
    trailing_collapsed: bool,
}

impl CueText {
    fn new() -> Self {
        Self {
            spans: Vec::new(),
            bytes: 0,
            full: false,
            pending_style: None,
            at_boundary: true,
            trailing_collapsed: false,
        }
    }

    fn flush_pending(&mut self) {
        if let Some(style) = self.pending_style.take() {
            self.push_capped(" ", style);
            self.trailing_collapsed = true;
        }
    }

    fn push_capped(&mut self, text: &str, style: SpanStyle) -> bool {
        if self.full {
            return false;
        }
        let remaining = MAX_CUE_TEXT_BYTES - self.bytes;
        if text.len() <= remaining {
            push_text(&mut self.spans, style, text);
            self.bytes += text.len();
            self.full = self.bytes == MAX_CUE_TEXT_BYTES;
            return !text.is_empty();
        }
        let mut end = 0;
        for (index, _) in text.char_indices() {
            if index > remaining {
                break;
            }
            end = index;
        }
        push_text(&mut self.spans, style, &text[..end]);
        self.bytes = MAX_CUE_TEXT_BYTES;
        self.full = true;
        end > 0
    }

    fn push_text(&mut self, text: &str, style: SpanStyle, space: SpaceMode) {
        if self.full {
            return;
        }
        if space == SpaceMode::Preserve {
            if text.is_empty() {
                return;
            }
            self.flush_pending();
            self.at_boundary = false;
            if self.push_capped(text, style) {
                self.trailing_collapsed = false;
            }
            return;
        }
        let mut run_start: Option<usize> = None;
        for (index, ch) in text.char_indices() {
            if is_xml_space(ch) {
                if let Some(start) = run_start.take()
                    && self.push_capped(&text[start..index], style)
                {
                    self.trailing_collapsed = false;
                }
                if self.full {
                    return;
                }
                if !self.at_boundary && self.pending_style.is_none() {
                    self.pending_style = Some(style);
                }
            } else {
                self.flush_pending();
                if self.full {
                    return;
                }
                self.at_boundary = false;
                if run_start.is_none() {
                    run_start = Some(index);
                }
            }
        }
        if let Some(start) = run_start
            && self.push_capped(&text[start..], style)
        {
            self.trailing_collapsed = false;
        }
    }

    fn push_break(&mut self) {
        self.pending_style = None;
        self.at_boundary = true;
        if self.full {
            return;
        }
        push_break(&mut self.spans);
        self.bytes += 1;
        self.full = self.bytes == MAX_CUE_TEXT_BYTES;
    }

    fn into_spans(mut self) -> Vec<Span> {
        if self.trailing_collapsed
            && let Some(Span::Text { text, .. }) = self.spans.last_mut()
        {
            text.pop();
            let empty = text.is_empty();
            if empty {
                self.spans.pop();
            }
        }
        self.spans
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Inherited {
    parent_start: MediaTime,
    container_end: Option<MediaTime>,
    overrides: StyleOverrides,
    region: Option<Region>,
    space: SpaceMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ElementState {
    overrides: StyleOverrides,
    region: Option<Region>,
    space: SpaceMode,
}

fn resolve_time(
    node: Node<'_, '_>,
    parent_start: MediaTime,
    parent_end: Option<MediaTime>,
    params: &TimeParams,
) -> Option<(MediaTime, Option<MediaTime>)> {
    let own_begin = match node.attribute("begin") {
        Some(text) => parse_time_expression(text, params)?,
        None => MediaTime::ZERO,
    };
    let own_end = match node.attribute("end") {
        Some(text) => Some(parse_time_expression(text, params)?),
        None => None,
    };
    let own_dur = match node.attribute("dur") {
        Some(text) => Some(parse_time_expression(text, params)?),
        None => None,
    };
    let start = parent_start.checked_add(own_begin)?;
    let own_end = match (own_end, own_dur) {
        (Some(end), Some(dur)) => Some(
            own_begin
                .checked_add(dur)
                .map_or(end, |dur_end| end.min(dur_end)),
        ),
        (Some(end), None) => Some(end),
        (None, Some(dur)) => Some(own_begin.checked_add(dur)?),
        (None, None) => None,
    };
    let local_end = match own_end {
        Some(end) => Some(parent_start.checked_add(end)?),
        None => None,
    };
    let end = match (local_end, parent_end) {
        (Some(end), Some(container_end)) => Some(end.min(container_end)),
        (Some(end), None) => Some(end),
        (None, Some(container_end)) => Some(container_end),
        (None, None) => None,
    };
    Some((start, end))
}

fn placement_for(region: Option<Region>, align: Option<Align>) -> Option<Placement> {
    let region_align = region.and_then(|region| region.style.align);
    let align = align.or(region_align);
    match region.and_then(|region| region.geometry) {
        Some(geometry) => {
            let align = align.unwrap_or(Align::Center);
            let position = match align {
                Align::Start => geometry.start,
                Align::Center => geometry.center,
                Align::End => geometry.end,
            };
            Some(Placement {
                line: Some(geometry.line),
                anchor: geometry.anchor,
                position: Some(position),
                align,
            })
        }
        None => align.map(|align| Placement {
            line: None,
            anchor: VerticalAnchor::Bottom,
            position: None,
            align,
        }),
    }
}

fn line_at(node: Node<'_, '_>) -> usize {
    node.document().text_pos_at(node.range().start).row as usize
}

struct Parser {
    params: TimeParams,
    styles: HashMap<String, StyleOverrides>,
    regions: HashMap<String, Region>,
    cues: Vec<Cue>,
    first_bad: Option<usize>,
}

impl Parser {
    fn new(root: Node<'_, '_>) -> Self {
        let params = parse_time_params(root);
        let (styles, regions) = collect_head(root);
        Self {
            params,
            styles,
            regions,
            cues: Vec::new(),
            first_bad: None,
        }
    }

    fn record_bad(&mut self, node: Node<'_, '_>) {
        if self.first_bad.is_none() {
            self.first_bad = Some(line_at(node));
        }
    }

    fn element_state(&self, node: Node<'_, '_>, inherited: Inherited) -> ElementState {
        let own = apply_overrides(node, &self.styles);
        let region = match node.attribute("region") {
            Some(id) => self.regions.get(id).copied(),
            None => inherited.region,
        };
        ElementState {
            overrides: own.combine(inherited.overrides),
            region,
            space: apply_space(node, inherited.space),
        }
    }

    fn visit_root(&mut self, root: Node<'_, '_>) {
        let inherited = Inherited {
            parent_start: MediaTime::ZERO,
            container_end: None,
            overrides: StyleOverrides::default(),
            region: None,
            space: apply_space(root, SpaceMode::Default),
        };
        self.visit_structure_children(root, inherited);
    }

    fn visit_structure_children(&mut self, node: Node<'_, '_>, inherited: Inherited) {
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "body" | "div" => self.visit_container(child, inherited),
                "p" => self.visit_p(child, inherited),
                _ => {}
            }
        }
    }

    fn visit_container(&mut self, node: Node<'_, '_>, inherited: Inherited) {
        let Some((start, end)) = resolve_time(
            node,
            inherited.parent_start,
            inherited.container_end,
            &self.params,
        ) else {
            self.record_bad(node);
            return;
        };
        if end.is_some_and(|end| end <= start) {
            self.record_bad(node);
            return;
        }
        let state = self.element_state(node, inherited);
        let child_inherited = Inherited {
            parent_start: start,
            container_end: end,
            overrides: state.overrides,
            region: state.region,
            space: state.space,
        };
        self.visit_structure_children(node, child_inherited);
    }

    fn visit_p(&mut self, node: Node<'_, '_>, inherited: Inherited) {
        let Some((start, end)) = resolve_time(
            node,
            inherited.parent_start,
            inherited.container_end,
            &self.params,
        ) else {
            self.record_bad(node);
            return;
        };
        let Some(end) = end else {
            self.record_bad(node);
            return;
        };
        if end <= start {
            self.record_bad(node);
            return;
        }
        let state = self.element_state(node, inherited);
        let position = placement_for(state.region, state.overrides.align);
        let content = Inherited {
            parent_start: start,
            container_end: Some(end),
            overrides: state.overrides,
            region: state.region,
            space: state.space,
        };
        let mut text = CueText::new();
        self.collect_content(node, content, &mut text);
        let mut spans = text.into_spans();
        trim_breaks(&mut spans);
        self.cues.push(Cue {
            start,
            end,
            text: spans,
            position,
        });
    }

    fn collect_content(&mut self, node: Node<'_, '_>, inherited: Inherited, text: &mut CueText) {
        let base_style = match inherited.region {
            Some(region) => inherited
                .overrides
                .combine(region.style)
                .apply(SpanStyle::default()),
            None => inherited.overrides.apply(SpanStyle::default()),
        };
        for child in node.children() {
            if child.is_text() {
                text.push_text(
                    child.text().unwrap_or_default(),
                    base_style,
                    inherited.space,
                );
            } else if child.is_element() {
                let Some((start, end)) = resolve_time(
                    child,
                    inherited.parent_start,
                    inherited.container_end,
                    &self.params,
                ) else {
                    self.record_bad(child);
                    continue;
                };
                if end.is_some_and(|end| end <= start) {
                    self.record_bad(child);
                    continue;
                }
                match child.tag_name().name() {
                    "br" => text.push_break(),
                    "span" => {
                        let state = self.element_state(child, inherited);
                        let span_inherited = Inherited {
                            parent_start: start,
                            container_end: end,
                            overrides: state.overrides,
                            region: state.region,
                            space: state.space,
                        };
                        self.collect_content(child, span_inherited, text);
                    }
                    _ => {}
                }
            }
        }
    }

    fn finish(mut self) -> Result<Vec<Cue>, ParseError> {
        if !self.cues.is_empty() {
            sort_cues(&mut self.cues);
            Ok(self.cues)
        } else if let Some(line) = self.first_bad {
            Err(ParseError::InvalidTime { line })
        } else {
            Ok(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;
    use std::time::{Duration, Instant};

    fn ns(value: i64) -> MediaTime {
        MediaTime::from_nanos(value)
    }

    fn ms(value: i64) -> MediaTime {
        MediaTime::from_millis(value).unwrap()
    }

    fn pct(hundredths: u16) -> Percent {
        Percent::from_hundredths(hundredths).unwrap()
    }

    fn colour(red: u8, green: u8, blue: u8) -> Colour {
        Colour { red, green, blue }
    }

    fn text(value: &str, style: SpanStyle) -> Span {
        Span::Text {
            text: value.to_owned(),
            style,
        }
    }

    fn plain(value: &str) -> Span {
        text(value, SpanStyle::default())
    }

    fn italic() -> SpanStyle {
        SpanStyle {
            italic: true,
            ..SpanStyle::default()
        }
    }

    fn bold() -> SpanStyle {
        SpanStyle {
            bold: true,
            ..SpanStyle::default()
        }
    }

    fn underlined() -> SpanStyle {
        SpanStyle {
            underline: true,
            ..SpanStyle::default()
        }
    }

    fn red() -> SpanStyle {
        SpanStyle {
            colour: Some(colour(255, 0, 0)),
            ..SpanStyle::default()
        }
    }

    fn bold_italic() -> SpanStyle {
        SpanStyle {
            bold: true,
            ..italic()
        }
    }

    fn cue(start: MediaTime, end: MediaTime, text: Vec<Span>, position: Option<Placement>) -> Cue {
        Cue {
            start,
            end,
            text,
            position,
        }
    }

    fn cue_ms(start: i64, end: i64, text: Vec<Span>, position: Option<Placement>) -> Cue {
        cue(ms(start), ms(end), text, position)
    }

    fn tt(body: &str) -> String {
        tt_with_attrs("", body)
    }

    fn tt_with_attrs(attrs: &str, body: &str) -> String {
        format!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\" \
             xmlns:tts=\"http://www.w3.org/ns/ttml#styling\" \
             xmlns:ttp=\"http://www.w3.org/ns/ttml#parameter\" {attrs}>\
             <body>{body}</body></tt>"
        )
    }

    fn tt_with_head(head: &str, body: &str) -> String {
        format!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\" \
             xmlns:tts=\"http://www.w3.org/ns/ttml#styling\" \
             xmlns:ttp=\"http://www.w3.org/ns/ttml#parameter\">\
             <head>{head}</head><body>{body}</body></tt>"
        )
    }

    fn default_params() -> TimeParams {
        TimeParams {
            frame_rate: Some(30),
            frame_rate_declared: false,
            multiplier: Some((1, 1)),
            sub_frame_rate: Some(1),
            tick_rate: None,
            tick_rate_invalid: false,
        }
    }

    fn nested_document(span_count: usize) -> String {
        let mut input = String::from(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\"><body><div>\
             <p begin=\"0s\" end=\"1s\">",
        );
        for _ in 0..span_count {
            input.push_str("<span>");
        }
        input.push('x');
        for _ in 0..span_count {
            input.push_str("</span>");
        }
        input.push_str("</p></div></body></tt>");
        input
    }

    fn element_with_attributes(name: &str, attributes: usize) -> String {
        let mut tag = format!("<{name}");
        for index in 0..attributes {
            write!(tag, " a{index}=\"v\"").unwrap();
        }
        tag.push_str("/>");
        tag
    }

    fn style_chain(prefix: &str, length: usize, deepest_attributes: &str) -> String {
        let mut styles = String::new();
        for index in 0..length {
            if index + 1 < length {
                write!(
                    styles,
                    "<style xml:id=\"{prefix}{index}\" style=\"{prefix}{}\"/>",
                    index + 1
                )
                .unwrap();
            } else {
                write!(
                    styles,
                    "<style xml:id=\"{prefix}{index}\" {deepest_attributes}/>"
                )
                .unwrap();
            }
        }
        styles
    }

    fn reverse_style_chain(prefix: &str, length: usize, deepest_attributes: &str) -> String {
        let mut styles = String::new();
        for index in (0..length).rev() {
            if index + 1 < length {
                write!(
                    styles,
                    "<style xml:id=\"{prefix}{index}\" style=\"{prefix}{}\"/>",
                    index + 1
                )
                .unwrap();
            } else {
                write!(
                    styles,
                    "<style xml:id=\"{prefix}{index}\" {deepest_attributes}/>"
                )
                .unwrap();
            }
        }
        styles
    }

    #[test]
    fn parses_clock_and_offset_times_with_begin_end_dur() {
        let input = tt(concat!(
            "<p begin=\"00:00:01.250\" end=\"00:00:03.500\">Clock</p>",
            "<p begin=\"1.5s\" dur=\"2s\">Offset</p>",
            "<p begin=\"500ms\" end=\"2s\">Millis</p>",
        ));
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(500, 2_000, vec![plain("Millis")], None),
                cue_ms(1_250, 3_500, vec![plain("Clock")], None),
                cue_ms(1_500, 3_500, vec![plain("Offset")], None),
            ]
        );

        let container = tt(concat!(
            "<div begin=\"1s\"><p begin=\"500ms\" end=\"1s\">Nested</p></div>",
            "<div begin=\"1s\" dur=\"3s\"><p begin=\"0s\">Inherited</p></div>",
        ));
        assert_eq!(
            parse(&container).unwrap(),
            vec![
                cue_ms(1_000, 4_000, vec![plain("Inherited")], None),
                cue_ms(1_500, 2_000, vec![plain("Nested")], None),
            ]
        );
    }

    #[test]
    fn parses_frame_and_tick_time_metrics() {
        let frame_clock = tt_with_attrs(
            "ttp:frameRate=\"25\"",
            "<p begin=\"00:00:01:12\" end=\"2s\">Frame clock</p>",
        );
        assert_eq!(
            parse(&frame_clock).unwrap(),
            vec![cue(
                ns(1_480_000_000),
                ms(2_000),
                vec![plain("Frame clock")],
                None
            )]
        );

        let frames = tt_with_attrs(
            "ttp:frameRate=\"25\"",
            "<p begin=\"50f\" end=\"3s\">Frames</p>",
        );
        assert_eq!(
            parse(&frames).unwrap(),
            vec![cue(
                ns(2_000_000_000),
                ms(3_000),
                vec![plain("Frames")],
                None
            )]
        );

        let ticks = tt_with_attrs(
            "ttp:tickRate=\"10000000\"",
            "<p begin=\"123456789t\" end=\"13s\">Ticks</p>",
        );
        assert_eq!(
            parse(&ticks).unwrap(),
            vec![cue(
                ns(12_345_678_900),
                ms(13_000),
                vec![plain("Ticks")],
                None
            )]
        );

        let default_tick = tt("<p begin=\"5t\" end=\"6s\">Default tick</p>");
        assert_eq!(
            parse(&default_tick).unwrap(),
            vec![cue(
                ns(5_000_000_000),
                ms(6_000),
                vec![plain("Default tick")],
                None
            )]
        );

        let multiplier = tt_with_attrs(
            "ttp:frameRate=\"24\" ttp:frameRateMultiplier=\"1000 1001\"",
            "<p begin=\"10f\" end=\"1s\">Multiplier</p>",
        );
        assert_eq!(
            parse(&multiplier).unwrap(),
            vec![cue(
                MediaTime::from_nanos(417_083_333),
                ms(1_000),
                vec![plain("Multiplier")],
                None
            )]
        );

        let container = tt_with_attrs(
            "ttp:frameRate=\"25\"",
            "<div begin=\"1s\"><p begin=\"00:00:00:12\" end=\"2s\">Nested frames</p></div>",
        );
        assert_eq!(
            parse(&container).unwrap(),
            vec![cue(
                ns(1_480_000_000),
                ms(3_000),
                vec![plain("Nested frames")],
                None
            )]
        );
    }

    #[test]
    fn tick_rate_defaults_use_effective_frame_rate_and_sub_frame_rate() {
        let sub_frame = tt_with_attrs(
            "ttp:frameRate=\"25\" ttp:subFrameRate=\"2\"",
            "<p begin=\"100t\" end=\"3s\">Sub-frame ticks</p>",
        );
        assert_eq!(
            parse(&sub_frame).unwrap(),
            vec![cue(
                ms(2_000),
                ms(3_000),
                vec![plain("Sub-frame ticks")],
                None
            )]
        );

        let multiplier_ticks = tt_with_attrs(
            "ttp:frameRate=\"24\" ttp:frameRateMultiplier=\"1000 1001\"",
            "<p begin=\"24t\" end=\"2s\">Multiplier ticks</p>",
        );
        assert_eq!(
            parse(&multiplier_ticks).unwrap(),
            vec![cue(
                ns(1_001_000_000),
                ms(2_000),
                vec![plain("Multiplier ticks")],
                None
            )]
        );

        let undeclared_frame_rate = tt_with_attrs(
            "ttp:frameRateMultiplier=\"1000 1001\"",
            "<p begin=\"5t\" end=\"6s\">Undeclared</p>",
        );
        assert_eq!(
            parse(&undeclared_frame_rate).unwrap(),
            vec![cue(ms(5_000), ms(6_000), vec![plain("Undeclared")], None)]
        );
    }

    #[test]
    fn text_inherits_and_clips_container_end() {
        let input = tt(concat!(
            "<div begin=\"0s\" end=\"5s\">",
            "<p begin=\"1s\">A</p>",
            "<p begin=\"1s\" end=\"8s\">B</p>",
            "</div>",
        ));
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(1_000, 5_000, vec![plain("A")], None),
                cue_ms(1_000, 5_000, vec![plain("B")], None),
            ]
        );

        let unresolvable = concat!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\">\n",
            "<body>\n",
            "<p begin=\"1s\">No end</p>\n",
            "</body></tt>",
        );
        assert_eq!(
            parse(unresolvable),
            Err(ParseError::InvalidTime { line: 3 })
        );

        let bounded = tt(concat!(
            "<p begin=\"0s\" end=\"1s\" dur=\"2s\">End earlier</p>",
            "<p begin=\"0s\" end=\"3s\" dur=\"1s\">Dur earlier</p>",
            "<p begin=\"0s\" end=\"2s\" dur=\"2s\">Equal</p>",
            "<p begin=\"2s\" end=\"5s\" dur=\"2s\">Offset dur earlier</p>",
            "<p begin=\"2s\" end=\"3s\" dur=\"2s\">Offset end earlier</p>",
        ));
        assert_eq!(
            parse(&bounded).unwrap(),
            vec![
                cue_ms(0, 1_000, vec![plain("End earlier")], None),
                cue_ms(0, 1_000, vec![plain("Dur earlier")], None),
                cue_ms(0, 2_000, vec![plain("Equal")], None),
                cue_ms(2_000, 4_000, vec![plain("Offset dur earlier")], None),
                cue_ms(2_000, 3_000, vec![plain("Offset end earlier")], None),
            ]
        );
    }

    #[test]
    fn invalid_time_expression_is_skipped_and_reported_when_no_cue_survives() {
        let mixed = tt(concat!(
            "<p begin=\"0s\" end=\"1s\">Good</p>",
            "<p begin=\"soon\" end=\"2s\">Bad syntax</p>",
            "<p begin=\"-1s\" end=\"2s\">Negative</p>",
            "<p begin=\"0s\" end=\"1s\">Also good</p>",
        ));
        assert_eq!(
            parse(&mixed).unwrap(),
            vec![
                cue_ms(0, 1_000, vec![plain("Good")], None),
                cue_ms(0, 1_000, vec![plain("Also good")], None),
            ]
        );

        let only_bad = concat!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\">\n",
            "<body>\n",
            "<p begin=\"soon\" end=\"2s\">x</p>\n",
            "<p begin=\"-1s\" end=\"2s\">y</p>\n",
            "</body>\n",
            "</tt>\n",
        );
        assert_eq!(parse(only_bad), Err(ParseError::InvalidTime { line: 3 }));

        assert_eq!(
            parse(&tt("<p begin=\"0s\" end=\"soon\">x</p>")),
            Err(ParseError::InvalidTime { line: 1 })
        );
        assert_eq!(
            parse(&tt("<p begin=\"0s\" dur=\"soon\">x</p>")),
            Err(ParseError::InvalidTime { line: 1 })
        );
    }

    #[test]
    fn parses_nested_spans_colour_styles_and_line_breaks() {
        let input = tt(concat!(
            "<p begin=\"0s\" end=\"1s\">",
            "<span tts:fontStyle=\"italic\">I</span>",
            "<span tts:fontWeight=\"bold\">B</span>",
            "<span tts:textDecoration=\"underline\">U</span>",
            "<span tts:color=\"#ff0000\">R</span>",
            "<span tts:color=\"rgb(255,0,0)\">G</span>",
            "<span tts:color=\"red\">N</span>",
            "<br/>",
            "<span tts:fontStyle=\"italic\">o<span tts:fontWeight=\"bold\">ut</span></span>",
            "</p>",
        ));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(
                0,
                1_000,
                vec![
                    text("I", italic()),
                    text("B", bold()),
                    text("U", underlined()),
                    text("RGN", red()),
                    Span::LineBreak,
                    text("o", italic()),
                    text("ut", bold_italic()),
                ],
                None,
            )]
        );

        let formatted = tt(concat!(
            "<p begin=\"0s\" end=\"1s\">\n",
            "   <span tts:fontStyle=\"italic\">Hi</span>\n",
            "</p>",
        ));
        assert_eq!(
            parse(&formatted).unwrap(),
            vec![cue_ms(0, 1_000, vec![text("Hi", italic())], None)]
        );
    }

    #[test]
    fn collapses_xml_whitespace_by_default_and_honours_preserve() {
        let pretty = tt("<p begin=\"0s\" end=\"1s\">Hello\n      world</p>");
        assert_eq!(
            parse(&pretty).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("Hello world")], None)]
        );

        let around_break = tt("<p begin=\"0s\" end=\"1s\"> a <br/> b </p>");
        assert_eq!(
            parse(&around_break).unwrap(),
            vec![cue_ms(
                0,
                1_000,
                vec![plain("a"), Span::LineBreak, plain("b")],
                None
            )]
        );

        let preserved = tt("<p begin=\"0s\" end=\"1s\" xml:space=\"preserve\"> a  b </p>");
        assert_eq!(
            parse(&preserved).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(" a  b ")], None)]
        );

        let inherited = tt(concat!(
            "<div xml:space=\"preserve\"><p begin=\"0s\" end=\"1s\"> a  b </p></div>",
            "<div xml:space=\"preserve\"><p begin=\"2s\" end=\"3s\" xml:space=\"default\"> a  b </p></div>",
        ));
        assert_eq!(
            parse(&inherited).unwrap(),
            vec![
                cue_ms(0, 1_000, vec![plain(" a  b ")], None),
                cue_ms(2_000, 3_000, vec![plain("a b")], None),
            ]
        );
    }

    #[test]
    fn leading_and_trailing_line_breaks_are_trimmed() {
        let edged = tt("<p begin=\"0s\" end=\"1s\"><br/>Hello<br/><br/></p>");
        assert_eq!(
            parse(&edged).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("Hello")], None)]
        );

        let interior = tt("<p begin=\"0s\" end=\"1s\">a<br/><br/>b</p>");
        assert_eq!(
            parse(&interior).unwrap(),
            vec![cue_ms(
                0,
                1_000,
                vec![plain("a"), Span::LineBreak, Span::LineBreak, plain("b")],
                None
            )]
        );
    }

    #[test]
    fn parses_style_references_and_region_placement() {
        let head = concat!(
            "<style xml:id=\"s1\" tts:fontStyle=\"italic\"/>",
            "<region xml:id=\"r1\" tts:origin=\"20% 80%\" tts:extent=\"60% 15%\" \
             tts:displayAlign=\"after\" tts:textAlign=\"start\"/>",
            "<region xml:id=\"r_no_extent\" tts:origin=\"20% 80%\" \
             tts:displayAlign=\"after\" tts:textAlign=\"start\"/>",
            "<region xml:id=\"r_center\" tts:origin=\"20% 80%\" tts:extent=\"60% 15%\" \
             tts:displayAlign=\"center\"/>",
            "<region xml:id=\"r_odd\" tts:origin=\"20% 20%\" tts:extent=\"60% 15.01%\" \
             tts:displayAlign=\"center\"/>",
        );
        let body = concat!(
            "<p begin=\"0s\" end=\"1s\" style=\"s1\" region=\"r1\">R1</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_no_extent\">No extent</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_center\">Center</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_odd\">Odd</p>",
            "<p begin=\"0s\" end=\"1s\" tts:textAlign=\"end\">Alone</p>",
        );
        let input = tt_with_head(head, body);
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![text("R1", italic())],
                    Some(Placement {
                        line: Some(pct(9_500)),
                        anchor: VerticalAnchor::Bottom,
                        position: Some(pct(2_000)),
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("No extent")],
                    Some(Placement {
                        line: Some(pct(8_000)),
                        anchor: VerticalAnchor::Bottom,
                        position: Some(pct(2_000)),
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Center")],
                    Some(Placement {
                        line: Some(pct(8_750)),
                        anchor: VerticalAnchor::Center,
                        position: Some(pct(5_000)),
                        align: Align::Center,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Odd")],
                    Some(Placement {
                        line: Some(pct(2_751)),
                        anchor: VerticalAnchor::Center,
                        position: Some(pct(5_000)),
                        align: Align::Center,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Alone")],
                    Some(Placement {
                        line: None,
                        anchor: VerticalAnchor::Bottom,
                        position: None,
                        align: Align::End,
                    }),
                ),
            ]
        );
    }

    #[test]
    fn non_percent_region_origin_is_ignored() {
        for origin in ["20px 30px", "10c 20c"] {
            let head =
                format!("<region xml:id=\"r1\" tts:origin=\"{origin}\" tts:extent=\"60% 15%\"/>");
            let body = "<p begin=\"0s\" end=\"1s\" region=\"r1\">Plain</p>";
            let input = tt_with_head(&head, body);
            assert_eq!(
                parse(&input).unwrap(),
                vec![cue_ms(0, 1_000, vec![plain("Plain")], None)],
                "origin {origin}"
            );
        }
    }

    #[test]
    fn non_percent_region_geometry_keeps_style_and_alignment() {
        let head = concat!(
            "<style xml:id=\"s\" tts:color=\"#ff0000\"/>",
            "<region xml:id=\"r_origin\" style=\"s\" tts:origin=\"20px 30px\" \
             tts:textAlign=\"end\" tts:fontStyle=\"italic\"/>",
            "<region xml:id=\"r_extent\" tts:origin=\"20% 30%\" tts:extent=\"10px 10px\" \
             tts:color=\"#00ff00\"/>",
        );
        let body = concat!(
            "<p begin=\"0s\" end=\"1s\" region=\"r_origin\">Origin</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_extent\">Extent</p>",
        );
        assert_eq!(
            parse(&tt_with_head(head, body)).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![text(
                        "Origin",
                        SpanStyle {
                            italic: true,
                            ..red()
                        }
                    )],
                    Some(Placement {
                        line: None,
                        anchor: VerticalAnchor::Bottom,
                        position: None,
                        align: Align::End,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![text(
                        "Extent",
                        SpanStyle {
                            colour: Some(colour(0, 255, 0)),
                            ..SpanStyle::default()
                        }
                    )],
                    None,
                ),
            ]
        );
    }

    #[test]
    fn doctype_is_refused_with_xml_limit() {
        assert_eq!(parse("<!DOCTYPE tt><tt/>"), Err(ParseError::XmlLimit));
        assert_eq!(
            parse("<!DOCTYPE tt [<!ENTITY a \"x\">]><tt>&a;</tt>"),
            Err(ParseError::XmlLimit)
        );
    }

    #[test]
    fn malformed_xml_is_refused_with_invalid_xml() {
        assert_eq!(
            parse("<tt><body><p>text</body></tt>"),
            Err(ParseError::InvalidXml)
        );
        assert_eq!(parse("<tt>"), Err(ParseError::InvalidXml));
        assert_eq!(parse(""), Err(ParseError::InvalidXml));
        assert_eq!(parse("<tt>&unknown;</tt>"), Err(ParseError::InvalidXml));
    }

    #[test]
    fn attribute_scan_handles_unterminated_constructs() {
        for input in ["<!--", "<![CDATA[", "<?", "<!X", "</", "<a", "=", "<"] {
            assert_eq!(check_attribute_count(input), Ok(()), "{input}");
        }
    }

    #[test]
    fn attribute_count_limit_is_enforced() {
        assert_eq!(MAX_ATTRIBUTES, 256);
        let at_limit = format!("<tt>{}</tt>", element_with_attributes("e", MAX_ATTRIBUTES));
        assert_eq!(parse(&at_limit), Ok(Vec::new()));
        let over_limit = format!(
            "<tt>{}</tt>",
            element_with_attributes("e", MAX_ATTRIBUTES + 1)
        );
        assert_eq!(parse(&over_limit), Err(ParseError::InvalidXml));

        for attribute in ["a=\">\"", "a='>'", "a=\"'>\""] {
            let mut bypass = format!("<tt><e {attribute}");
            for index in 0..MAX_ATTRIBUTES {
                write!(bypass, " b{index}=\"v\"").unwrap();
            }
            bypass.push_str("/></tt>");
            assert_eq!(parse(&bypass), Err(ParseError::InvalidXml), "{attribute}");
        }

        for construct in ["<!-- \" -->", "<![CDATA[\"]]>", "<?pi \"?>"] {
            let over_limit = element_with_attributes("e", MAX_ATTRIBUTES + 1);
            let input = format!("<tt>{construct}{over_limit}</tt>");
            assert_eq!(parse(&input), Err(ParseError::InvalidXml), "{construct}");
        }

        let mut unterminated = String::from("<tt");
        for index in 0..=MAX_ATTRIBUTES {
            write!(unterminated, " xmlns:a{index}=\"v\"").unwrap();
        }
        assert_eq!(
            check_attribute_count(&unterminated),
            Err(ParseError::InvalidXml)
        );
        assert_eq!(parse(&unterminated), Err(ParseError::InvalidXml));

        let mut many = String::from("<tt>");
        for _ in 0..200 {
            many.push_str(&element_with_attributes("e", 100));
        }
        many.push_str("</tt>");
        assert_eq!(parse(&many), Ok(Vec::new()));

        let equals = "=".repeat(MAX_ATTRIBUTES + 1);
        let ignored_equals = format!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\">\
             <body><div><!-- {equals} --><?pi {equals} ?>\
             <p begin=\"0s\" end=\"1s\" x=\"{equals}\">Hi\
             <metadata><![CDATA[{equals}]]></metadata></p>\
             </div></body></tt>"
        );
        assert_eq!(
            parse(&ignored_equals).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("Hi")], None)]
        );
    }

    #[test]
    fn attribute_limit_scan_rejects_massive_attribute_counts_quickly() {
        let tag = element_with_attributes("e", 65_535);
        let input = format!("<tt>{tag}</tt>");
        // Call the linear pre-scan directly: `parse` would hand this input to roxmltree when the
        // pre-scan is disabled, whose pairwise duplicate check takes ~18 s (ADR-0053).
        let start = Instant::now();
        assert_eq!(check_attribute_count(&input), Err(ParseError::InvalidXml));
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_secs(2), "scan took {elapsed:?}");
    }

    #[test]
    fn more_than_the_node_limit_is_refused() {
        assert_eq!(MAX_NODES, 100_000);
        let mut input = String::from("<tt>");
        for _ in 0..MAX_NODES {
            input.push_str("<e/>");
        }
        input.push_str("</tt>");
        assert_eq!(parse(&input), Err(ParseError::XmlLimit));
    }

    #[test]
    fn nesting_deeper_than_64_is_refused() {
        assert_eq!(MAX_DEPTH, 64);
        assert_eq!(
            parse(&nested_document(60)).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("x")], None)]
        );
        assert_eq!(parse(&nested_document(61)), Err(ParseError::XmlLimit));
    }

    #[test]
    fn bad_cue_is_skipped_and_good_cues_kept() {
        let mixed = tt(concat!(
            "<p begin=\"soon\" end=\"2s\">Bad</p>",
            "<p begin=\"0s\" end=\"1s\">Good</p>",
            "<p begin=\"2s\" end=\"2s\">Zero</p>",
            "<p begin=\"3s\" end=\"2s\">Reversed</p>",
            "<p begin=\"1s\" end=\"1.5s\">Also good</p>",
        ));
        assert_eq!(
            parse(&mixed).unwrap(),
            vec![
                cue_ms(0, 1_000, vec![plain("Good")], None),
                cue_ms(1_000, 1_500, vec![plain("Also good")], None),
            ]
        );

        let only_bad = concat!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\">\n",
            "<body>\n",
            "<p begin=\"2s\" end=\"2s\">Zero</p>\n",
            "<p begin=\"3s\" end=\"2s\">Reversed</p>\n",
            "</body></tt>",
        );
        assert_eq!(parse(only_bad), Err(ParseError::InvalidTime { line: 3 }));
    }

    #[test]
    fn cues_are_sorted_and_overlaps_are_kept() {
        let input = tt(concat!(
            "<p begin=\"5s\" end=\"6s\">Late</p>",
            "<p begin=\"1s\" end=\"4s\">Long first</p>",
            "<p begin=\"1s\" end=\"2s\">Short first</p>",
            "<p begin=\"3s\" end=\"7s\">Overlap</p>",
        ));
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(1_000, 4_000, vec![plain("Long first")], None),
                cue_ms(1_000, 2_000, vec![plain("Short first")], None),
                cue_ms(3_000, 7_000, vec![plain("Overlap")], None),
                cue_ms(5_000, 6_000, vec![plain("Late")], None),
            ]
        );
    }

    #[test]
    fn region_midpoint_rounds_half_up_for_odd_width() {
        let head = "<region xml:id=\"r\" tts:origin=\"20% 20%\" tts:extent=\"15.01% 15.01%\" \
                    tts:displayAlign=\"center\"/>";
        let input = tt_with_head(
            head,
            "<p begin=\"0s\" end=\"1s\" region=\"r\">Odd width</p>",
        );
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(
                0,
                1_000,
                vec![plain("Odd width")],
                Some(Placement {
                    line: Some(pct(2_751)),
                    anchor: VerticalAnchor::Center,
                    position: Some(pct(2_751)),
                    align: Align::Center,
                }),
            )]
        );
    }

    #[test]
    fn fixture_sample_ttml_parses_expected_cues() {
        let cues = parse(include_str!("../tests/fixtures/formats/sample.ttml")).unwrap();
        let italic_yellow = SpanStyle {
            italic: true,
            colour: Some(colour(255, 204, 0)),
            ..SpanStyle::default()
        };
        let bold_italic_yellow = SpanStyle {
            bold: true,
            ..italic_yellow
        };
        let red = SpanStyle {
            colour: Some(colour(255, 0, 0)),
            ..SpanStyle::default()
        };
        assert_eq!(
            cues,
            vec![
                cue(
                    ms(1_000),
                    ms(3_000),
                    vec![
                        text("A lantern ", italic_yellow),
                        text("glows", bold_italic_yellow),
                        text(" by the door", italic_yellow),
                    ],
                    Some(Placement {
                        line: Some(pct(3_000)),
                        anchor: VerticalAnchor::Bottom,
                        position: Some(pct(5_000)),
                        align: Align::Center,
                    }),
                ),
                cue(
                    ms(2_500),
                    ms(4_000),
                    vec![
                        text("The quiet street", red),
                        Span::LineBreak,
                        text("stays empty", red),
                    ],
                    None,
                ),
            ]
        );
    }

    #[test]
    fn valid_document_without_cues_is_empty() {
        assert_eq!(parse(&tt("")).unwrap(), Vec::<Cue>::new());
        assert_eq!(parse("<tt/>").unwrap(), Vec::<Cue>::new());
        assert_eq!(
            parse("<tt><head><styling/></head><body/></tt>").unwrap(),
            Vec::<Cue>::new()
        );
    }

    #[test]
    fn container_styles_region_and_align_are_inherited_and_overridden() {
        let head = concat!(
            "<style xml:id=\"s1\" tts:fontStyle=\"italic\" tts:color=\"#ff0000\"/>",
            "<style xml:id=\"s2\" tts:fontWeight=\"bold\"/>",
            "<style tts:textDecoration=\"underline\"/>",
            "<region xml:id=\"r1\" tts:origin=\"10% 20%\" tts:extent=\"30% 40%\"/>",
        );
        let body = concat!(
            "<div style=\"s1\" region=\"r1\" tts:textAlign=\"start\">",
            "<p begin=\"0s\" end=\"1s\">Inherited</p>",
            "<p begin=\"1s\" end=\"2s\" style=\"missing s2 s1\" tts:textAlign=\"end\" \
             tts:fontStyle=\"normal\" tts:color=\"bogus\">Override</p>",
            "</div>",
        );
        let input = tt_with_head(head, body);
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![text("Inherited", red_with_italic())],
                    Some(Placement {
                        line: Some(pct(2_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(1_000)),
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    1_000,
                    2_000,
                    vec![text("Override", bold_red())],
                    Some(Placement {
                        line: Some(pct(2_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(4_000)),
                        align: Align::End,
                    }),
                ),
            ]
        );
    }

    #[test]
    fn style_and_region_definitions_outside_head_are_ignored() {
        let input = concat!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\" \
             xmlns:tts=\"http://www.w3.org/ns/ttml#styling\">",
            "<body>",
            "<head><style xml:id=\"nested\" tts:fontStyle=\"italic\"/>",
            "<region xml:id=\"nested_r\" tts:origin=\"10% 10%\"/></head>",
            "<div><style xml:id=\"s\" tts:fontStyle=\"italic\"/>",
            "<region xml:id=\"r\" tts:origin=\"10% 10%\"/>",
            "<p begin=\"0s\" end=\"1s\" style=\"s nested\" region=\"r\">A</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"nested\" region=\"nested_r\">B</p>",
            "</div></body></tt>",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                cue_ms(0, 1_000, vec![plain("A")], None),
                cue_ms(0, 1_000, vec![plain("B")], None),
            ]
        );
    }

    #[test]
    fn chained_styles_resolve_align_cycles_and_depth_limit() {
        let head = format!(
            "<style xml:id=\"align\" tts:textAlign=\"left\"/>\
             <style xml:id=\"outer\" tts:fontStyle=\"italic\"/>\
             <style xml:id=\"inner\" style=\"outer\" tts:fontWeight=\"bold\"/>\
             <style xml:id=\"missing_ref\" style=\"missing\" tts:color=\"#ff0000\"/>\
             <style xml:id=\"cycle_a\" style=\"cycle_b\" tts:fontStyle=\"italic\"/>\
             <style xml:id=\"cycle_b\" style=\"cycle_a\" tts:color=\"#ff0000\"/>\
             {} {} {}",
            style_chain("deep", 8, "tts:textDecoration=\"underline\""),
            style_chain("too_deep", 9, "tts:fontStyle=\"italic\""),
            reverse_style_chain("reverse", 9, "tts:fontStyle=\"italic\"")
        );
        let body = concat!(
            "<p begin=\"0s\" end=\"1s\" style=\"align\">Align</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"align\" tts:textAlign=\"right\">Inline</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"inner\">Chain</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"missing_ref\">Missing</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"cycle_a\">Cycle</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"deep0\">Deep</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"too_deep0\">Too deep</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"too_deep7\">Too deep tail</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"cycle_b\">Cycle B</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"reverse0\">Reverse deep</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"reverse1\">Reverse tail</p>",
        );
        let input = tt_with_head(&head, body);
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Align")],
                    Some(Placement {
                        line: None,
                        anchor: VerticalAnchor::Bottom,
                        position: None,
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Inline")],
                    Some(Placement {
                        line: None,
                        anchor: VerticalAnchor::Bottom,
                        position: None,
                        align: Align::End,
                    }),
                ),
                cue_ms(0, 1_000, vec![text("Chain", bold_italic())], None),
                cue_ms(0, 1_000, vec![text("Missing", red())], None),
                cue_ms(0, 1_000, vec![text("Cycle", red_with_italic())], None,),
                cue_ms(0, 1_000, vec![text("Deep", underlined())], None),
                cue_ms(0, 1_000, vec![plain("Too deep")], None),
                cue_ms(0, 1_000, vec![text("Too deep tail", italic())], None),
                cue_ms(0, 1_000, vec![text("Cycle B", red_with_italic())], None),
                cue_ms(0, 1_000, vec![plain("Reverse deep")], None),
                cue_ms(0, 1_000, vec![text("Reverse tail", italic())], None),
            ]
        );
    }

    #[test]
    fn region_and_container_text_styles_combine_by_precedence() {
        let head = concat!(
            "<style xml:id=\"region_style\" tts:fontStyle=\"italic\" tts:color=\"#ff0000\"/>",
            "<style xml:id=\"div_style\" tts:fontWeight=\"bold\" tts:color=\"#00ff00\"/>",
            "<style xml:id=\"p_style\" tts:fontStyle=\"normal\" tts:textDecoration=\"underline\"/>",
            "<style xml:id=\"first\" tts:color=\"#0000ff\" tts:fontWeight=\"normal\"/>",
            "<style xml:id=\"second\" tts:color=\"#ff0000\" tts:fontWeight=\"bold\"/>",
            "<style xml:id=\"multi\" style=\"first second\"/>",
            "<style xml:id=\"align_end\" tts:textAlign=\"end\"/>",
            "<region xml:id=\"r\" style=\"region_style\" tts:origin=\"10% 80%\" \
             tts:extent=\"40% 10%\" tts:textAlign=\"start\"/>",
        );
        let body = concat!(
            "<div style=\"div_style\" region=\"r\">",
            "<p begin=\"0s\" end=\"1s\" style=\"p_style\">Styled</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"align_end\">Aligned</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"first second\">Last wins</p>",
            "<p begin=\"0s\" end=\"1s\" style=\"multi\">Merged refs</p>",
            "</div>",
        );
        let input = tt_with_head(head, body);
        let green_bold = SpanStyle {
            colour: Some(colour(0, 255, 0)),
            ..bold()
        };
        let styled = SpanStyle {
            underline: true,
            ..green_bold
        };
        let aligned = SpanStyle {
            italic: true,
            ..green_bold
        };
        let last_wins = SpanStyle {
            italic: true,
            ..bold_red()
        };
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![text("Styled", styled)],
                    Some(Placement {
                        line: Some(pct(8_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(1_000)),
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![text("Aligned", aligned)],
                    Some(Placement {
                        line: Some(pct(8_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(5_000)),
                        align: Align::End,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![text("Last wins", last_wins)],
                    Some(Placement {
                        line: Some(pct(8_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(1_000)),
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![text("Merged refs", last_wins)],
                    Some(Placement {
                        line: Some(pct(8_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(1_000)),
                        align: Align::Start,
                    }),
                ),
            ]
        );
    }

    #[test]
    fn region_referenced_styles_apply_alignment_and_text_style() {
        let head = concat!(
            "<style xml:id=\"base\" tts:fontStyle=\"italic\" tts:textAlign=\"left\"/>",
            "<style xml:id=\"region_style\" style=\"base\" tts:color=\"#ff0000\"/>",
            "<region xml:id=\"r\" style=\"region_style\" tts:origin=\"10% 80%\" \
             tts:extent=\"40% 10%\"/>",
            "<region xml:id=\"r_inline\" style=\"base\" tts:origin=\"20% 70%\" \
             tts:extent=\"50% 10%\" tts:textAlign=\"right\"/>",
        );
        let body = concat!(
            "<p begin=\"0s\" end=\"1s\" region=\"r\">Region</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_inline\">Inline</p>",
        );
        let input = tt_with_head(head, body);
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![text("Region", red_with_italic())],
                    Some(Placement {
                        line: Some(pct(8_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(1_000)),
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![text("Inline", italic())],
                    Some(Placement {
                        line: Some(pct(7_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(7_000)),
                        align: Align::End,
                    }),
                ),
            ]
        );
    }

    #[test]
    fn region_placement_follows_effective_alignment_within_the_region_box() {
        let head = "<region xml:id=\"r\" tts:origin=\"15% 70%\" tts:extent=\"50% 20%\" tts:displayAlign=\"before\"/>";
        let body = concat!(
            "<p begin=\"0s\" end=\"1s\" region=\"r\" tts:textAlign=\"start\">Start</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r\" tts:textAlign=\"center\">Center</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r\" tts:textAlign=\"end\">End</p>",
        );
        let input = tt_with_head(head, body);
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Start")],
                    Some(Placement {
                        line: Some(pct(7_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(1_500)),
                        align: Align::Start,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Center")],
                    Some(Placement {
                        line: Some(pct(7_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(4_000)),
                        align: Align::Center,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("End")],
                    Some(Placement {
                        line: Some(pct(7_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(6_500)),
                        align: Align::End,
                    }),
                ),
            ]
        );
    }

    fn red_with_italic() -> SpanStyle {
        SpanStyle {
            italic: true,
            colour: Some(colour(255, 0, 0)),
            ..SpanStyle::default()
        }
    }

    fn bold_red() -> SpanStyle {
        SpanStyle {
            bold: true,
            colour: Some(colour(255, 0, 0)),
            ..SpanStyle::default()
        }
    }

    #[test]
    fn region_placement_saturates_and_handles_extent_edges() {
        let head = concat!(
            "<style tts:fontStyle=\"italic\"/>",
            "<region tts:origin=\"0% 0%\"/>",
            "<region xml:id=\"r_end\" tts:origin=\"10% 10%\" tts:extent=\"30% 20%\" \
             tts:textAlign=\"end\"/>",
            "<region xml:id=\"r_saturated\" tts:origin=\"80% 80%\" tts:extent=\"30% 30%\" \
             tts:displayAlign=\"AFTER\" tts:textAlign=\"end\"/>",
            "<region xml:id=\"r_bad_extent\" tts:origin=\"10% 10%\" \
             tts:extent=\"10px 10px\"/>",
            "<region xml:id=\"r_no_origin\" tts:textAlign=\"start\"/>",
        );
        let body = concat!(
            "<p begin=\"0s\" end=\"1s\" region=\"r_end\">End</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_saturated\">Sat</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_bad_extent\">Bad extent</p>",
            "<p begin=\"0s\" end=\"1s\" region=\"r_no_origin\">No origin</p>",
        );
        let input = tt_with_head(head, body);
        assert_eq!(
            parse(&input).unwrap(),
            vec![
                cue_ms(
                    0,
                    1_000,
                    vec![plain("End")],
                    Some(Placement {
                        line: Some(pct(1_000)),
                        anchor: VerticalAnchor::Top,
                        position: Some(pct(4_000)),
                        align: Align::End,
                    }),
                ),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("Sat")],
                    Some(Placement {
                        line: Some(pct(10_000)),
                        anchor: VerticalAnchor::Bottom,
                        position: Some(pct(10_000)),
                        align: Align::End,
                    }),
                ),
                cue_ms(0, 1_000, vec![plain("Bad extent")], None),
                cue_ms(
                    0,
                    1_000,
                    vec![plain("No origin")],
                    Some(Placement {
                        line: None,
                        anchor: VerticalAnchor::Bottom,
                        position: None,
                        align: Align::Start,
                    }),
                ),
            ]
        );
    }

    #[test]
    fn invalid_parameter_attributes_invalidate_dependent_expressions() {
        let cases = [
            (
                "ttp:frameRate=\"0\"",
                "<p begin=\"00:00:00:00\" end=\"1s\">x</p>",
            ),
            ("ttp:frameRate=\"abc\"", "<p begin=\"1f\" end=\"1s\">x</p>"),
            (
                "ttp:frameRate=\"25\" ttp:frameRateMultiplier=\"1\"",
                "<p begin=\"1f\" end=\"1s\">x</p>",
            ),
            (
                "ttp:frameRate=\"25\" ttp:frameRateMultiplier=\"1 2 3\"",
                "<p begin=\"1f\" end=\"1s\">x</p>",
            ),
            (
                "ttp:frameRate=\"25\" ttp:frameRateMultiplier=\"0 1\"",
                "<p begin=\"1f\" end=\"1s\">x</p>",
            ),
            (
                "ttp:frameRate=\"25\" ttp:subFrameRate=\"0\"",
                "<p begin=\"1t\" end=\"1s\">x</p>",
            ),
            ("ttp:tickRate=\"0\"", "<p begin=\"1t\" end=\"1s\">x</p>"),
            (
                "ttp:frameRate=\"25\" ttp:frameRateMultiplier=\"1 0\"",
                "<p begin=\"1f\" end=\"1s\">x</p>",
            ),
        ];
        for (attrs, body) in cases {
            assert_eq!(
                parse(&tt_with_attrs(attrs, body)),
                Err(ParseError::InvalidTime { line: 1 }),
                "{attrs}"
            );
        }
        assert!(
            parse(&tt_with_attrs(
                "ttp:frameRate=\"0\"",
                "<p begin=\"0s\" end=\"1s\">ok</p>"
            ))
            .is_ok()
        );
    }

    #[test]
    fn time_overflow_paths_skip_cues_and_are_reported() {
        let cases = [
            "<p begin=\"10000000000s\" end=\"1s\">Too large</p>",
            "<div begin=\"9000000000s\"><p begin=\"1000000000s\" end=\"1s\">Start</p></div>",
            "<p begin=\"9000000000s\" dur=\"1000000000s\">Dur</p>",
            "<div begin=\"9000000000s\"><p begin=\"0s\" end=\"1000000000s\">End</p></div>",
        ];
        for body in cases {
            assert_eq!(
                parse(&tt(body)),
                Err(ParseError::InvalidTime { line: 1 }),
                "{body}"
            );
        }

        let both_overflow =
            tt("<p begin=\"9000000000s\" end=\"9000000001s\" dur=\"1000000000s\">Big</p>");
        assert_eq!(
            parse(&both_overflow).unwrap(),
            vec![cue(
                ns(9_000_000_000_000_000_000),
                ns(9_000_000_001_000_000_000),
                vec![plain("Big")],
                None
            )]
        );
    }

    #[test]
    fn invalid_container_and_span_times_skip_subtrees() {
        let input = concat!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\">\n",
            "<body>\n",
            "<div begin=\"soon\"><p begin=\"0s\" end=\"1s\">Hidden</p></div>\n",
            "<p begin=\"0s\" end=\"1s\">Good</p>\n",
            "<p begin=\"0s\" end=\"1s\">a<span begin=\"soon\">bad</span>b</p>\n",
            "</body>\n",
            "</tt>\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                cue_ms(0, 1_000, vec![plain("Good")], None),
                cue_ms(0, 1_000, vec![plain("ab")], None),
            ]
        );

        let only_bad = concat!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\">\n",
            "<body>\n",
            "<div begin=\"soon\"><p begin=\"0s\" end=\"1s\">Hidden</p></div>\n",
            "</body>\n",
            "</tt>\n",
        );
        assert_eq!(parse(only_bad), Err(ParseError::InvalidTime { line: 3 }));
    }

    #[test]
    fn reversed_timed_elements_are_skipped() {
        let mixed = tt(concat!(
            "<div begin=\"5s\" end=\"3s\"><p begin=\"0s\" end=\"1s\">Hidden</p></div>",
            "<p begin=\"0s\" end=\"1s\">Good</p>",
            "<p begin=\"0s\" end=\"1s\">a<span begin=\"2s\" end=\"1s\">bad</span>b</p>",
            "<p begin=\"0s\" end=\"1s\">c<span begin=\"1s\" end=\"1s\">equal</span>d</p>",
            "<p begin=\"0s\" end=\"1s\">e<span begin=\"2s\">late</span>f</p>",
            "<p begin=\"0s\" end=\"1s\">g<br begin=\"2s\" end=\"1s\"/>h</p>",
        ));
        assert_eq!(
            parse(&mixed).unwrap(),
            vec![
                cue_ms(0, 1_000, vec![plain("Good")], None),
                cue_ms(0, 1_000, vec![plain("ab")], None),
                cue_ms(0, 1_000, vec![plain("cd")], None),
                cue_ms(0, 1_000, vec![plain("ef")], None),
                cue_ms(0, 1_000, vec![plain("gh")], None),
            ]
        );

        let reversed_container = tt(concat!(
            "<div begin=\"5s\" end=\"3s\">",
            "<p begin=\"0s\" end=\"1s\">Hidden</p>",
            "</div>",
        ));
        assert_eq!(
            parse(&reversed_container),
            Err(ParseError::InvalidTime { line: 1 })
        );

        let equal_container = tt(concat!(
            "<div begin=\"5s\" end=\"5s\">",
            "<p begin=\"5s\" end=\"6s\">Hidden</p>",
            "</div>",
        ));
        assert_eq!(
            parse(&equal_container),
            Err(ParseError::InvalidTime { line: 1 })
        );
    }

    #[test]
    fn xml_whitespace_entities_comments_and_preserve_line_endings_work() {
        let whitespace = tt("<p begin=\"0s\" end=\"1s\">a\tb\nc&#13;d  e</p>");
        assert_eq!(
            parse(&whitespace).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("a b c d e")], None)]
        );

        let entities = tt("<p begin=\"0s\" end=\"1s\">A &amp; B &lt; C</p>");
        assert_eq!(
            parse(&entities).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("A & B < C")], None)]
        );

        let ignored = tt("<p begin=\"0s\" end=\"1s\">a<!-- note --><metadata>b</metadata>c</p>");
        assert_eq!(
            parse(&ignored).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("ac")], None)]
        );

        let unknown_space = tt("<p begin=\"0s\" end=\"1s\" xml:space=\"bogus\"> a  b </p>");
        assert_eq!(
            parse(&unknown_space).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("a b")], None)]
        );

        let preserved_crlf = concat!(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\" xml:space=\"preserve\"><body>",
            "<p begin=\"0s\" end=\"1s\">a\r\n  b</p>",
            "</body></tt>",
        );
        assert_eq!(
            parse(preserved_crlf).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain("a\n  b")], None)]
        );
    }

    #[test]
    fn cue_text_is_capped_at_byte_boundary_and_drops_content_after_cap() {
        let at_cap = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = tt(&format!(
            "<p begin=\"0s\" end=\"1s\">{at_cap}<br/>ignored</p>"
        ));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&at_cap)], None)]
        );

        let over_cap = format!("{at_cap}b");
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{over_cap}</p>"));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&at_cap)], None)]
        );

        let kept = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let multibyte = format!("{kept}éb");
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{multibyte}</p>"));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&kept)], None)]
        );

        let partial = format!("{kept}aé");
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{partial}</p>"));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(
                0,
                1_000,
                vec![plain(&"a".repeat(MAX_CUE_TEXT_BYTES))],
                None
            )]
        );

        let kept_ascii = "a".repeat(MAX_CUE_TEXT_BYTES - 2);
        let before_multibyte = format!("{kept_ascii} é");
        let input = tt(&format!(
            "<p begin=\"0s\" end=\"1s\">{before_multibyte}</p>"
        ));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&kept_ascii)], None)]
        );

        let full_run_word = format!("{}a b", "x".repeat(MAX_CUE_TEXT_BYTES - 1));
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{full_run_word}</p>"));
        let expected = format!("{}a", "x".repeat(MAX_CUE_TEXT_BYTES - 1));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&expected)], None)]
        );

        let spaced_word = format!("{} a b", "x".repeat(MAX_CUE_TEXT_BYTES - 2));
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{spaced_word}</p>"));
        let expected = format!("{} a", "x".repeat(MAX_CUE_TEXT_BYTES - 2));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&expected)], None)]
        );

        let spaced_trunc = format!("{} ab", "a".repeat(MAX_CUE_TEXT_BYTES - 2));
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{spaced_trunc}</p>"));
        let expected = format!("{} a", "a".repeat(MAX_CUE_TEXT_BYTES - 2));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&expected)], None)]
        );
    }

    #[test]
    fn cue_text_cap_counts_line_breaks_and_handles_long_runs() {
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{kept}<br/>b</p>"));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&kept)], None)]
        );

        let spaced = "a ".repeat(MAX_CUE_TEXT_BYTES);
        let input = tt(&format!("<p begin=\"0s\" end=\"1s\">{spaced}</p>"));
        let expected = format!("{}a", "a ".repeat(MAX_CUE_TEXT_BYTES / 2 - 1));
        assert_eq!(
            parse(&input).unwrap(),
            vec![cue_ms(0, 1_000, vec![plain(&expected)], None)]
        );
    }

    #[test]
    fn cue_text_builder_handles_empty_preserve_and_full_edges() {
        let mut empty_default = CueText::new();
        empty_default.push_text("", SpanStyle::default(), SpaceMode::Default);
        assert!(empty_default.into_spans().is_empty());

        let mut empty_preserve = CueText::new();
        empty_preserve.push_text("", SpanStyle::default(), SpaceMode::Preserve);
        assert!(empty_preserve.into_spans().is_empty());

        let mut trailing_space = CueText::new();
        trailing_space.push_text("a ", SpanStyle::default(), SpaceMode::Default);
        assert_eq!(trailing_space.into_spans(), vec![plain("a")]);

        let mut preserve_after_space = CueText::new();
        preserve_after_space.push_text("a ", SpanStyle::default(), SpaceMode::Default);
        preserve_after_space.push_text(" b", SpanStyle::default(), SpaceMode::Preserve);
        assert_eq!(preserve_after_space.into_spans(), vec![plain("a  b")]);

        let capped = "a".repeat(MAX_CUE_TEXT_BYTES);
        let mut full = CueText::new();
        full.push_text(&capped, SpanStyle::default(), SpaceMode::Default);
        full.push_text("ignored", SpanStyle::default(), SpaceMode::Default);
        full.push_break();
        assert_eq!(full.into_spans(), vec![plain(&capped)]);

        let italic_run = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let mut mixed = CueText::new();
        mixed.push_text(&italic_run, italic(), SpaceMode::Default);
        mixed.push_text(" ", SpanStyle::default(), SpaceMode::Default);
        mixed.push_text("é", SpanStyle::default(), SpaceMode::Default);
        assert_eq!(mixed.into_spans(), vec![text(&italic_run, italic())]);

        let truncated_run = "a".repeat(MAX_CUE_TEXT_BYTES - 2);
        let mut preserve_truncated = CueText::new();
        preserve_truncated.push_text(
            &format!("{truncated_run} "),
            SpanStyle::default(),
            SpaceMode::Default,
        );
        preserve_truncated.push_text("é", SpanStyle::default(), SpaceMode::Preserve);
        assert_eq!(preserve_truncated.into_spans(), vec![plain(&truncated_run)]);

        let almost_full = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let mut preserve_after_full = CueText::new();
        preserve_after_full.push_text(
            &format!("{almost_full} "),
            SpanStyle::default(),
            SpaceMode::Default,
        );
        preserve_after_full.push_text("b", SpanStyle::default(), SpaceMode::Preserve);
        assert_eq!(preserve_after_full.into_spans(), vec![plain(&almost_full)]);
    }

    #[test]
    fn positive_integer_multiplier_decimal_and_fraction_helpers_cover_edges() {
        assert_eq!(parse_positive_integer("1"), Some(1));
        assert_eq!(parse_positive_integer(" 25 "), Some(25));
        assert_eq!(parse_positive_integer(""), None);
        assert_eq!(parse_positive_integer("   "), None);
        assert_eq!(parse_positive_integer("0"), None);
        assert_eq!(parse_positive_integer("-1"), None);
        assert_eq!(parse_positive_integer("+1"), None);
        assert_eq!(parse_positive_integer("1a"), None);
        assert_eq!(parse_positive_integer(&"9".repeat(40)), None);

        assert_eq!(parse_multiplier("1000 1001"), Some((1000, 1001)));
        assert_eq!(parse_multiplier(" 1  2 "), Some((1, 2)));
        assert_eq!(parse_multiplier(""), None);
        assert_eq!(parse_multiplier("1"), None);
        assert_eq!(parse_multiplier("1 2 3"), None);
        assert_eq!(parse_multiplier("1 x"), None);
        assert_eq!(parse_multiplier("0 1"), None);

        assert_eq!(parse_decimal("12"), Some((12, 1)));
        assert_eq!(parse_decimal("1.50"), Some((150, 100)));
        assert_eq!(parse_decimal("0.0"), Some((0, 10)));
        for invalid in ["", ".", "1.", ".5", "+1", "-1", "1a", "1.2.3", "1..2", " 1"] {
            assert_eq!(parse_decimal(invalid), None, "{invalid}");
        }
        assert_eq!(parse_decimal(&"9".repeat(40)), None);
        assert_eq!(parse_decimal(&format!("0.{}", "0".repeat(40))), None);
        assert_eq!(parse_decimal(&format!("{}.9", i128::MAX)), None);
        let max_div_10 = i128::MAX / 10;
        assert_eq!(parse_decimal(&format!("{max_div_10}.9")), None);

        assert_eq!(parse_fraction_digits("05"), Some((5, 100)));
        assert_eq!(parse_fraction_digits("5"), Some((5, 10)));
        assert_eq!(parse_fraction_digits(""), None);
        assert_eq!(parse_fraction_digits("1a"), None);
        assert_eq!(parse_fraction_digits("+5"), None);
        assert_eq!(parse_fraction_digits("-5"), None);
        assert_eq!(parse_fraction_digits(&"9".repeat(40)), None);
        assert_eq!(parse_fraction_digits(&"0".repeat(40)), None);

        assert_eq!(seconds_to_media_time(1, 2), Some(ns(500_000_000)));
        assert_eq!(seconds_to_media_time(5, 10_000_000_000), Some(ns(1)));
        assert_eq!(seconds_to_media_time(4, 10_000_000_000), Some(ns(0)));
        assert_eq!(seconds_to_media_time(15, 10_000_000_000), Some(ns(2)));
        assert_eq!(seconds_to_media_time(25, 10_000_000_000), Some(ns(3)));
        assert_eq!(
            seconds_to_media_time(i128::from(i64::MAX), 1_000_000_000),
            Some(ns(i64::MAX))
        );
        assert_eq!(
            seconds_to_media_time(i128::from(i64::MAX) + 1, 1_000_000_000),
            None
        );
        assert_eq!(seconds_to_media_time(i128::MAX, 1), None);
    }

    #[test]
    fn time_expression_clock_forms_and_boundaries() {
        let params = default_params();
        assert_eq!(
            parse_time_expression("00:00:00.123456789", &params),
            Some(ns(123_456_789))
        );
        assert_eq!(
            parse_time_expression("00:59:59", &params),
            Some(ns(3_599_000_000_000))
        );
        assert_eq!(
            parse_time_expression("100:00:00", &params),
            Some(ns(360_000_000_000_000))
        );
        let fractional_cases = [
            ("5", 500_000_000),
            ("05", 50_000_000),
            ("005", 5_000_000),
            ("0005", 500_000),
            ("00005", 50_000),
            ("000005", 5_000),
            ("0000005", 500),
            ("00000005", 50),
            ("000000005", 5),
        ];
        for (fraction, expected) in fractional_cases {
            let expression = format!("00:00:00.{fraction}");
            assert_eq!(
                parse_time_expression(&expression, &params),
                Some(ns(expected)),
                "{expression}"
            );
        }
        for invalid in [
            "00:00:00.",
            "00:00:00.1234567890",
            "00:00:00.x",
            "00:00:00.1.2",
            "00:00:00.+5",
            "00:00:00.-5",
            "00:60:00",
            "00:00:60",
            "1:00:00",
            "000:00",
            "00:000:00",
            "00:00:000",
            "00:00:00:00:00",
            "a0:00:00",
            "00:0a:00",
            "00:00:0a",
            "00:00:01:5",
            "00:00:01:123",
            "00:00:01:30",
            "00:00:01:31",
            "00:00:01:29.5",
            "1:00:00:00",
            "a0:00:00:00",
            "00:60:00:00",
            "00:00:60:00",
            "00:00:00:0a",
        ] {
            assert_eq!(parse_time_expression(invalid, &params), None, "{invalid}");
        }
        assert_eq!(
            parse_time_expression("00:00:01:29", &params),
            Some(ns(1_966_666_667))
        );
    }

    #[test]
    fn time_expression_offset_units_and_rounding() {
        let params = default_params();
        assert_eq!(
            parse_time_expression(" 1s ", &params),
            Some(ns(1_000_000_000))
        );
        assert_eq!(
            parse_time_expression("1h", &params),
            Some(ns(3_600_000_000_000))
        );
        assert_eq!(
            parse_time_expression("2m", &params),
            Some(ns(120_000_000_000))
        );
        assert_eq!(
            parse_time_expression("1.25ms", &params),
            Some(ns(1_250_000))
        );
        assert_eq!(
            parse_time_expression("0.5m", &params),
            Some(ns(30_000_000_000))
        );
        assert_eq!(parse_time_expression("10f", &params), Some(ns(333_333_333)));
        assert_eq!(
            parse_time_expression("2.5t", &params),
            Some(ns(2_500_000_000))
        );
        assert_eq!(parse_time_expression("0.0000000005s", &params), Some(ns(1)));
        assert_eq!(parse_time_expression("0.0000000004s", &params), Some(ns(0)));
        assert_eq!(parse_time_expression("0.0000000015s", &params), Some(ns(2)));
        for invalid in [
            "", "s", "1x", "1é", "1.", ".5s", "1.s", "1.2.3s", "1e2s", "+1s", "-1s", "1.+5s",
            "1.-5s", "00:00", "ms",
        ] {
            assert_eq!(parse_time_expression(invalid, &params), None, "{invalid}");
        }
        assert_eq!(parse_time_expression(&":".repeat(100_000), &params), None);
    }

    #[test]
    fn time_expression_overflow_paths() {
        let params = default_params();
        let max_hours = i128::MAX / 3600;
        assert_eq!(
            parse_time_expression(&format!("{max_hours}:59:59"), &params),
            None
        );
        assert_eq!(
            parse_time_expression(&format!("{}:00:00", i128::MAX), &params),
            None
        );
        assert_eq!(
            parse_time_expression(&format!("{max_hours}:59:59:00"), &params),
            None
        );
        assert_eq!(
            parse_time_expression(&format!("{max_hours}:00:00:00"), &params),
            None
        );
        assert_eq!(
            parse_time_expression(&format!("{}s", i128::MAX), &params),
            None
        );
        assert_eq!(
            parse_time_expression(&format!("{}h", i128::MAX), &params),
            None
        );
        assert_eq!(
            parse_time_expression(&format!("{}m", i128::MAX), &params),
            None
        );
        let tiny_ms = format!("0.{}1ms", "0".repeat(37));
        assert_eq!(parse_time_expression(&tiny_ms, &params), None);
        assert_eq!(
            parse_time_expression(&format!("{max_hours}:00:00.5"), &params),
            None
        );
        assert_eq!(
            parse_time_expression("4726143985013034214769091769885669:36:12.9", &params),
            None
        );
    }

    #[test]
    fn time_expression_custom_parameter_overflow_paths() {
        let mut custom = default_params();
        custom.frame_rate = None;
        assert_eq!(parse_time_expression("1f", &custom), None);
        let mut custom = default_params();
        custom.multiplier = None;
        assert_eq!(parse_time_expression("1f", &custom), None);
        let mut custom = default_params();
        custom.frame_rate = Some(1);
        custom.multiplier = Some((1, i128::MAX));
        assert_eq!(parse_time_expression("2f", &custom), None);
        let mut custom = default_params();
        custom.frame_rate = Some(i128::MAX);
        custom.multiplier = Some((2, 1));
        assert_eq!(parse_time_expression("00:00:00:00", &custom), None);
        let mut custom = default_params();
        custom.multiplier = None;
        assert_eq!(parse_time_expression("00:00:00:00", &custom), None);

        let mut custom = default_params();
        custom.frame_rate = Some(30);
        custom.multiplier = Some((1, i128::MAX));
        assert_eq!(parse_time_expression("01:00:00:01", &custom), None);
        assert_eq!(parse_time_expression("00:00:00:02", &custom), None);
        let mut custom = default_params();
        custom.frame_rate = Some(i128::MAX);
        custom.multiplier = Some((1, 1));
        assert_eq!(parse_time_expression("0.1f", &custom), None);
        let mut custom = default_params();
        custom.frame_rate = Some(1);
        custom.multiplier = Some((i128::MAX, 1));
        assert_eq!(parse_time_expression("0.1f", &custom), None);

        let mut custom = default_params();
        custom.tick_rate = Some(i128::MAX);
        assert_eq!(parse_time_expression("0.1t", &custom), None);
        let mut custom = default_params();
        custom.tick_rate_invalid = true;
        assert_eq!(parse_time_expression("1t", &custom), None);
        let mut custom = default_params();
        custom.frame_rate_declared = true;
        custom.frame_rate = None;
        assert_eq!(parse_time_expression("1t", &custom), None);
        let mut custom = default_params();
        custom.frame_rate_declared = true;
        custom.multiplier = None;
        assert_eq!(parse_time_expression("1t", &custom), None);
        let mut custom = default_params();
        custom.frame_rate_declared = true;
        custom.sub_frame_rate = None;
        assert_eq!(parse_time_expression("1t", &custom), None);
        let mut custom = default_params();
        custom.frame_rate_declared = true;
        custom.frame_rate = Some(1);
        custom.multiplier = Some((1, i128::MAX));
        custom.sub_frame_rate = Some(1);
        assert_eq!(parse_time_expression("2t", &custom), None);
        let mut custom = default_params();
        custom.frame_rate_declared = true;
        custom.frame_rate = Some(i128::MAX);
        custom.multiplier = Some((1, 1));
        custom.sub_frame_rate = Some(1);
        assert_eq!(parse_time_expression("0.1t", &custom), None);
        let mut custom = default_params();
        custom.frame_rate_declared = true;
        custom.frame_rate = Some(1);
        custom.multiplier = Some((i128::MAX, 1));
        custom.sub_frame_rate = Some(1);
        assert_eq!(parse_time_expression("0.1t", &custom), None);
        let mut custom = default_params();
        custom.frame_rate_declared = true;
        custom.frame_rate = Some(1);
        custom.multiplier = Some((1, 1));
        custom.sub_frame_rate = Some(i128::MAX);
        assert_eq!(parse_time_expression("0.1t", &custom), None);
    }

    #[test]
    fn percent_and_style_value_helpers_cover_accepted_and_rejected_forms() {
        assert_eq!(parse_percent("0%").unwrap().hundredths(), 0);
        assert_eq!(parse_percent("100%").unwrap().hundredths(), 10_000);
        assert_eq!(parse_percent("15.01%").unwrap().hundredths(), 1_501);
        assert_eq!(parse_percent("15.25%").unwrap().hundredths(), 1_525);
        assert_eq!(parse_percent("5.5%").unwrap().hundredths(), 550);
        assert_eq!(parse_percent("20%").unwrap().hundredths(), 2_000);
        for invalid in [
            "",
            "%",
            "20",
            "101%",
            "100.01%",
            "1.234%",
            "1.%",
            ".5%",
            "1.a%",
            "1.2.3%",
            "-1%",
            "+1%",
            "abc%",
            "99999999999999999999%",
            " 20%",
        ] {
            assert_eq!(parse_percent(invalid), None, "{invalid}");
        }

        assert_eq!(
            parse_percent_pair(" 20%   80% ").map(|(x, y)| (x.hundredths(), y.hundredths())),
            Some((2_000, 8_000))
        );
        for invalid in ["", "20%", "20% 30% 40%", "20px 30%", "20% 30px"] {
            assert_eq!(parse_percent_pair(invalid), None, "{invalid}");
        }

        for (value, expected) in [
            ("start", Some(Align::Start)),
            ("left", Some(Align::Start)),
            ("START", Some(Align::Start)),
            ("center", Some(Align::Center)),
            ("middle", None),
            ("CENTER", Some(Align::Center)),
            ("end", Some(Align::End)),
            ("right", Some(Align::End)),
            ("RIGHT", Some(Align::End)),
            ("bogus", None),
        ] {
            assert_eq!(parse_align(value), expected, "{value}");
        }

        assert_eq!(parse_font_style("italic"), Some(true));
        assert_eq!(parse_font_style("oblique"), Some(true));
        assert_eq!(parse_font_style("ITALIC"), Some(true));
        assert_eq!(parse_font_style("normal"), Some(false));
        assert_eq!(parse_font_style("bogus"), None);

        assert_eq!(parse_font_weight("bold"), Some(true));
        assert_eq!(parse_font_weight("BOLD"), Some(true));
        assert_eq!(parse_font_weight("normal"), Some(false));
        assert_eq!(parse_font_weight("bogus"), None);

        assert_eq!(parse_text_decoration("underline"), Some(true));
        assert_eq!(parse_text_decoration("UNDERLINE"), Some(true));
        assert_eq!(parse_text_decoration("underline lineThrough"), Some(true));
        assert_eq!(parse_text_decoration("lineThrough"), None);
        assert_eq!(parse_text_decoration("none"), Some(false));
        assert_eq!(parse_text_decoration("none overline"), Some(false));
        assert_eq!(parse_text_decoration("noUnderline"), Some(false));
        assert_eq!(parse_text_decoration("bogus"), None);
    }
}
