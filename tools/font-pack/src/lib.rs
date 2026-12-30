//! Fonts packed for the Android download. [`unpack`] gives back the same file, byte for byte.
//!
//! Most of a font is the `glyf` table: per letter a header, one flag per point, then the points.
//! An ordinary compressor finds little in that mixture. Here each kind of value goes into a stream
//! of its own (points as in WOFF2), and what can be worked out again is left out: the `loca` table,
//! the box around a letter, the way the flags are written. A letter that would not come back
//! exactly is kept as it is, and a font without such a table is only compressed.
//!
//! The letters of a large font are put together again in parts, by several threads.

const MAGIC: &[u8; 8] = b"GBFONT1\n";
const WHOLE: u8 = 0;
const GLYPHS: u8 = 1;

// How a letter is kept.
const EMPTY: u8 = 0;
const RAW: u8 = 1;
/// Flag runs of two are written as a repeat, or only runs of three and more.
const REPEAT_FROM_2: u8 = 2;
const REPEAT_FROM_3: u8 = 3;
/// Added when the box in the file is not the box around the points.
const OWN_BOX: u8 = 4;
/// Added when a step of 255 takes two bytes, as FontForge writes it, though one is enough.
const LONG_255: u8 = 8;

const KINDS: usize = 0;
const CONTOURS: usize = 1;
const INSTRUCTIONS: usize = 2;
const POINT_KINDS: usize = 3;
const POINT_VALUES: usize = 4;
const BOXES: usize = 5;
const RAW_LETTERS: usize = 6;
/// The streams of the letters; the other tables follow in one more.
const LETTER_STREAMS: usize = 7;
const REST: usize = 7;
const STREAMS: usize = 8;
type Streams = [Vec<u8>; STREAMS];

/// Letters in one part: a Chinese font has five parts, any other font one.
const PART: usize = 8192;

pub fn is_packed(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

/// The font file that was given to [`pack`], or `None` when the data is damaged.
pub fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    let mut input = Reader { data, at: 0 };
    if input.take(8)? != MAGIC {
        return None;
    }
    let kind = input.u8()?;
    let size = input.u32()?;
    let font = match kind {
        WHOLE => input.stream()?,
        GLYPHS => join_glyphs(&mut input, size)?,
        _ => return None,
    };
    (font.len() == size).then_some(font)
}

/// Packs a font file. What it returns has been unpacked again and compared.
pub fn pack(font: &[u8]) -> Vec<u8> {
    let whole = || {
        let mut out = head(WHOLE, font.len());
        put_stream(&mut out, font);
        out
    };
    let packed = [1, 2, 4]
        .into_iter()
        .filter_map(|align| split_glyphs(font, align))
        .min_by_key(|(streams, _)| streams[RAW_LETTERS].len())
        .map(|(streams, mut out)| {
            for stream in &streams {
                put_stream(&mut out, stream);
            }
            out
        })
        .filter(|packed| unpack(packed).as_deref() == Some(font))
        .unwrap_or_else(whole);
    assert!(unpack(&packed).as_deref() == Some(font), "a packed font must open again");
    packed
}

fn head(kind: u8, size: usize) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.push(kind);
    put_u32(&mut out, size);
    out
}

fn put_u32(out: &mut Vec<u8>, value: usize) {
    out.extend(u32::try_from(value).expect("a font is smaller than 4 GB").to_le_bytes());
}

fn put_stream(out: &mut Vec<u8>, data: &[u8]) {
    let mut packer = zstd::bulk::Compressor::new(22).expect("zstd starts");
    packer.include_checksum(true).expect("zstd knows checksums");
    let packed = packer.compress(data).expect("zstd compresses in memory");
    put_u32(out, data.len());
    put_u32(out, packed.len());
    out.extend(packed);
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    #[inline]
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let part = self.data.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(part)
    }

    #[inline]
    fn u8(&mut self) -> Option<u8> {
        let value = *self.data.get(self.at)?;
        self.at += 1;
        Some(value)
    }

    fn u32(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize)
    }

    /// Big-endian, as in a font file.
    #[inline]
    fn be16(&mut self) -> Option<usize> {
        let b = self.take(2)?;
        Some(usize::from(b[0]) << 8 | usize::from(b[1]))
    }

    /// One byte below 255, else 255 and two bytes.
    #[inline]
    fn count(&mut self) -> Option<usize> {
        match self.u8()? {
            255 => self.be16(),
            small => Some(usize::from(small)),
        }
    }

    fn skip_stream(&mut self) -> Option<()> {
        self.u32()?;
        let packed = self.u32()?;
        self.take(packed).map(|_| ())
    }

    fn stream(&mut self) -> Option<Vec<u8>> {
        let size = self.u32()?;
        let packed = self.u32()?;
        let data = zstd::bulk::decompress(self.take(packed)?, size).ok()?;
        (data.len() == size).then_some(data)
    }
}

fn put_count(out: &mut Vec<u8>, count: usize) {
    if count < 255 {
        out.push(count as u8);
    } else {
        out.push(255);
        out.extend((count as u16).to_be_bytes());
    }
}

/// Where a font keeps its letters.
struct Tables {
    glyf: (usize, usize),
    loca: (usize, usize),
    long_loca: bool,
}

fn find_tables(font: &[u8]) -> Option<Tables> {
    let mut input = Reader { data: font, at: 4 };
    let count = input.be16()?;
    let mut found = [None; 3];
    for entry in font.get(12..12 + 16 * count)?.chunks_exact(16) {
        let number = |at: usize| u32::from_be_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
        let slot = match &entry[..4] {
            b"glyf" => 0,
            b"loca" => 1,
            b"head" => 2,
            _ => continue,
        };
        font.get(number(8)..number(8).checked_add(number(12))?)?;
        found[slot] = Some((number(8), number(12)));
    }
    let [glyf, loca, head] = found;
    input.at = head?.0 + 50;
    Some(Tables { glyf: glyf?, loca: loca?, long_loca: input.be16()? != 0 })
}

/// The streams of a font whose letters begin at multiples of `align`, and what stands before them.
fn split_glyphs(font: &[u8], align: usize) -> Option<(Streams, Vec<u8>)> {
    let tables = find_tables(font)?;
    let (glyf, loca) = (tables.glyf, tables.loca);
    let mut places = Reader { data: &font[loca.0..loca.0 + loca.1], at: 0 };
    let mut offsets = Vec::new();
    while places.at < places.data.len() {
        let high = places.be16()?;
        offsets.push(if tables.long_loca { high << 16 | places.be16()? } else { high * 2 });
    }
    // The table must end with its last letter.
    let end = *offsets.last()?;
    if end > glyf.1 {
        return None;
    }
    let letters = &font[glyf.0..glyf.0 + end];
    let mut streams = Streams::default();
    // Where each part begins, in the letters and in every stream, and then where the last one ends.
    let mut parts = Vec::new();
    let place = |at: usize, streams: &Streams| {
        let mut place = [at; 1 + LETTER_STREAMS];
        for (place, stream) in place[1..].iter_mut().zip(streams) {
            *place = stream.len();
        }
        place
    };
    for (index, pair) in offsets.windows(2).enumerate() {
        if index % PART == 0 {
            parts.push(place(pair[0], &streams));
        }
        let letter = letters.get(pair[0]..pair[1])?;
        if letter.is_empty() {
            streams[KINDS].push(EMPTY);
        } else if split_letter(letter, align, &mut streams).is_none() {
            streams[KINDS].push(RAW);
            put_u32(&mut streams[RAW_LETTERS], letter.len());
            streams[RAW_LETTERS].extend(letter);
        }
    }
    parts.push(place(end, &streams));
    let mut out = head(GLYPHS, font.len());
    out.push(align as u8);
    out.push(tables.long_loca as u8);
    for value in [glyf.0, end, loca.0, loca.1] {
        put_u32(&mut out, value);
    }
    let (first, second) = if glyf.0 < loca.0 { ((glyf.0, end), loca) } else { (loca, (glyf.0, end)) };
    put_u32(&mut out, parts.len());
    parts.into_iter().flatten().for_each(|value| put_u32(&mut out, value));
    streams[REST].extend(&font[..first.0]);
    streams[REST].extend(font.get(first.0 + first.1..second.0)?);
    streams[REST].extend(&font[second.0 + second.1..]);
    Some((streams, out))
}

/// Adds a letter to the streams, or changes nothing and returns `None` when it must stay as it is.
fn split_letter(letter: &[u8], align: usize, streams: &mut Streams) -> Option<()> {
    let mut input = Reader { data: letter, at: 0 };
    let contours = input.be16()?;
    if contours == 0 || contours > 0x7fff {
        return None; // Built from other letters.
    }
    let own_box = input.take(8)?;
    let mut sizes = Vec::with_capacity(contours);
    let mut points = 0;
    for _ in 0..contours {
        let end = input.be16()? + 1;
        sizes.push(end.checked_sub(points)?);
        points = end;
    }
    let instruction_count = input.be16()?;
    let instructions = input.take(instruction_count)?;
    let mut flags = Vec::with_capacity(points);
    while flags.len() < points {
        let flag = input.u8()?;
        let times = if flag & 8 != 0 { usize::from(input.u8()?) + 1 } else { 1 };
        flags.resize(flags.len() + times, flag & !8);
    }
    if flags.len() != points {
        return None;
    }
    let mut steps = vec![(0, 0); points];
    for (step, flag) in steps.iter_mut().zip(&flags) {
        step.0 = read_step(&mut input, flag & 2 != 0, flag & 16 != 0)?;
    }
    for (step, flag) in steps.iter_mut().zip(&flags) {
        step.1 = read_step(&mut input, flag & 4 != 0, flag & 32 != 0)?;
    }

    // Write the letter as `unpack` will, and keep the way that gives the same bytes.
    let on: Vec<bool> = flags.iter().map(|flag| flag & 1 != 0).collect();
    let has_255 = steps.iter().any(|&(x, y)| x == 255 || y == 255);
    let mut kinds = Vec::new();
    for long in if has_255 { &[0, LONG_255][..] } else { &[0] } {
        for own in [0, OWN_BOX] {
            kinds.extend([REPEAT_FROM_2, REPEAT_FROM_3].map(|repeat| repeat + own + long));
        }
    }
    let kind = kinds.into_iter().find(|kind| {
        let mut written = Vec::with_capacity(letter.len());
        let mut points = Points::default();
        for (&(x, y), &on) in steps.iter().zip(&on) {
            points.add(on, x, y, kind & LONG_255 != 0);
        }
        let own = (kind & OWN_BOX != 0).then_some(own_box);
        write_letter(&mut written, &sizes, instructions, &points, kind & 3, own);
        written.resize(written.len().next_multiple_of(align), 0);
        written == letter
    })?;

    streams[KINDS].push(kind);
    if kind & OWN_BOX != 0 {
        streams[BOXES].extend(own_box);
    }
    put_count(&mut streams[CONTOURS], contours);
    for size in sizes {
        put_count(&mut streams[CONTOURS], size);
    }
    put_count(&mut streams[INSTRUCTIONS], instruction_count);
    streams[INSTRUCTIONS].extend(instructions);
    for ((x, y), on) in steps.into_iter().zip(on) {
        put_point(streams, on, x, y);
    }
    Some(())
}

fn read_step(input: &mut Reader, short: bool, same: bool) -> Option<i32> {
    Some(match (short, same) {
        (true, true) => i32::from(input.u8()?),
        (true, false) => -i32::from(input.u8()?),
        (false, true) => 0,
        (false, false) => i32::from(input.be16()? as u16 as i16),
    })
}

/// WOFF2's way to write a point: a kind (on the curve or not, signs, sizes) and one to four bytes.
fn put_point(streams: &mut Streams, on: bool, x: i32, y: i32) {
    let (ax, ay) = (x.unsigned_abs(), y.unsigned_abs());
    let (sx, sy) = (u32::from(x >= 0), u32::from(y >= 0));
    let signs = sx + 2 * sy;
    let values = &mut streams[POINT_VALUES];
    let kind = if x == 0 && ay < 1280 {
        values.push(ay as u8);
        ((ay >> 8) << 1) + sy
    } else if y == 0 && ax < 1280 {
        values.push(ax as u8);
        10 + ((ax >> 8) << 1) + sx
    } else if (1..65).contains(&ax) && (1..65).contains(&ay) {
        let (ax, ay) = (ax - 1, ay - 1);
        values.push(((ax & 15) << 4 | (ay & 15)) as u8);
        20 + (ax & 0x30) + ((ay & 0x30) >> 2) + signs
    } else if (1..769).contains(&ax) && (1..769).contains(&ay) {
        let (ax, ay) = (ax - 1, ay - 1);
        values.extend([ax as u8, ay as u8]);
        84 + 12 * (ax >> 8) + 4 * (ay >> 8) + signs
    } else if ax < 4096 && ay < 4096 {
        values.extend([(ax >> 4) as u8, ((ax & 15) << 4 | ay >> 8) as u8, ay as u8]);
        120 + signs
    } else {
        values.extend((ax as u16).to_be_bytes());
        values.extend((ay as u16).to_be_bytes());
        124 + signs
    };
    streams[POINT_KINDS].push(kind as u8 | if on { 0 } else { 128 });
}

#[inline]
fn take_point(kinds: &mut Reader, values: &mut Reader) -> Option<(bool, i32, i32)> {
    let kind = kinds.u8()?;
    let on = kind & 128 == 0;
    let kind = i32::from(kind & 127);
    let signed = |value: i32, plus: i32| if plus != 0 { value } else { -value };
    let mut value = || values.u8().map(i32::from);
    let (x, y) = match kind {
        0..=9 => (0, signed((kind >> 1 << 8) + value()?, kind & 1)),
        10..=19 => (signed((kind - 10) >> 1 << 8 | value()?, kind & 1), 0),
        _ => {
            // The signs stand in the last two bits, because every group begins at a multiple of 4.
            let (ax, ay) = match kind {
                20..=83 => {
                    let (high, low) = (kind - 20, value()?);
                    ((high & 0x30 | low >> 4) + 1, ((high & 0x0c) << 2 | low & 15) + 1)
                }
                84..=119 => {
                    let high = kind - 84;
                    (((high / 12) << 8 | value()?) + 1, ((high % 12 >> 2) << 8 | value()?) + 1)
                }
                120..=123 => {
                    let (a, b, c) = (value()?, value()?, value()?);
                    (a << 4 | b >> 4, (b & 15) << 8 | c)
                }
                _ => (value()? << 8 | value()?, value()? << 8 | value()?),
            };
            (signed(ax, kind & 1), signed(ay, kind & 2))
        }
    };
    Some((on, x, y))
}

/// The points of a letter, ready to be written: the flags, and the steps in both directions.
#[derive(Default)]
struct Points {
    flags: Vec<u8>,
    x: Vec<u8>,
    y: Vec<u8>,
    place: (i32, i32),
    /// xMin, yMin, xMax, yMax
    around: Option<[i32; 4]>,
}

impl Points {
    fn clear(&mut self) {
        self.flags.clear();
        self.x.clear();
        self.y.clear();
        self.place = (0, 0);
        self.around = None;
    }

    #[inline]
    fn add(&mut self, on: bool, x: i32, y: i32, long_255: bool) {
        let x_flag = write_step(&mut self.x, x, 2, 16, long_255);
        let y_flag = write_step(&mut self.y, y, 4, 32, long_255);
        self.flags.push(u8::from(on) | x_flag | y_flag);
        self.place = (self.place.0 + x, self.place.1 + y);
        let (x, y) = self.place;
        let [a, b, c, d] = self.around.unwrap_or([x, y, x, y]);
        self.around = Some([a.min(x), b.min(y), c.max(x), d.max(y)]);
    }
}

#[inline]
fn write_step(out: &mut Vec<u8>, step: i32, short: u8, same: u8, long_255: bool) -> u8 {
    match step {
        0 => same,
        1..=255 if step < 255 || !long_255 => {
            out.push(step as u8);
            short | same
        }
        -255..=-1 => {
            out.push(-step as u8);
            short
        }
        _ => {
            out.extend((step as i16).to_be_bytes());
            0
        }
    }
}

fn write_letter(
    out: &mut Vec<u8>,
    sizes: &[usize],
    instructions: &[u8],
    points: &Points,
    repeat: u8,
    own_box: Option<&[u8]>,
) {
    out.extend((sizes.len() as u16).to_be_bytes());
    match own_box {
        Some(own) => out.extend(own),
        None => {
            for side in points.around.unwrap_or_default() {
                out.extend((side as i16).to_be_bytes());
            }
        }
    }
    let mut end = 0;
    for size in sizes {
        end += size;
        out.extend((end as u16).wrapping_sub(1).to_be_bytes());
    }
    out.extend((instructions.len() as u16).to_be_bytes());
    out.extend(instructions);
    let shortest = usize::from(repeat);
    let mut rest = &points.flags[..];
    while let Some(&flag) = rest.first() {
        let run = rest.iter().take(256).take_while(|other| **other == flag).count();
        if run >= shortest {
            out.extend([flag | 8, (run - 1) as u8]);
        } else {
            out.extend(&rest[..run]);
        }
        rest = &rest[run..];
    }
    out.extend(&points.x);
    out.extend(&points.y);
}

fn join_glyphs(input: &mut Reader, size: usize) -> Option<Vec<u8>> {
    let align = usize::from(input.u8()?);
    if !matches!(align, 1 | 2 | 4) {
        return None;
    }
    let long_loca = input.u8()? != 0;
    let glyf = (input.u32()?, input.u32()?);
    let loca = (input.u32()?, input.u32()?);
    let mut places = Vec::new();
    for _ in 0..input.u32()? {
        let mut place = [0; 1 + LETTER_STREAMS];
        for value in &mut place {
            *value = input.u32()?;
        }
        places.push(place);
    }
    // The points are the largest by far, and the slowest to open.
    let mut readers = Vec::new();
    for _ in 0..STREAMS {
        let start = input.at;
        input.skip_stream()?;
        readers.push(Reader { data: &input.data[start..input.at], at: 0 });
    }
    let streams: Vec<Vec<u8>> = std::thread::scope(|scope| {
        let mut values = readers.remove(POINT_VALUES);
        let values = scope.spawn(move || values.stream());
        let mut streams = readers.iter_mut().map(Reader::stream).collect::<Option<Vec<_>>>()?;
        streams.insert(POINT_VALUES, values.join().ok()??);
        Some(streams)
    })?;
    let parts: Vec<_> = std::thread::scope(|scope| {
        let mut threads = Vec::new();
        for pair in places.windows(2) {
            let mut readers = [const { Reader { data: &[], at: 0 } }; LETTER_STREAMS];
            for (index, reader) in readers.iter_mut().enumerate() {
                reader.data = streams[index].get(pair[0][1 + index]..pair[1][1 + index])?;
            }
            let size = pair[1][0].checked_sub(pair[0][0]).filter(|size| *size <= glyf.1)?;
            threads.push(scope.spawn(move || join_part(readers, size, align)));
        }
        threads.into_iter().map(|part| part.join().ok()?).collect::<Option<_>>()
    })?;

    let mut places = Vec::with_capacity(loca.1);
    let mut end = 0;
    let lengths = parts.iter().flat_map(|(_, lengths): &(Vec<u8>, Vec<u32>)| lengths);
    for length in std::iter::once(&0).chain(lengths) {
        end += length;
        if long_loca {
            places.extend(end.to_be_bytes());
        } else {
            places.extend(((end / 2) as u16).to_be_bytes());
        }
    }
    if end as usize != glyf.1 || places.len() != loca.1 {
        return None;
    }

    let mut font = Vec::with_capacity(size);
    let mut rest = Reader { data: &streams[REST], at: 0 };
    let mut tables = [(glyf.0, true), (loca.0, false)];
    tables.sort();
    for (at, letters) in tables {
        font.extend(rest.take(at.checked_sub(font.len())?)?);
        if letters {
            parts.iter().for_each(|(letters, _)| font.extend(letters));
        } else {
            font.extend(&places);
        }
    }
    font.extend(&rest.data[rest.at..]);
    Some(font)
}

/// The letters of one part, and how long each of them is.
fn join_part(streams: [Reader; LETTER_STREAMS], size: usize, align: usize) -> Option<(Vec<u8>, Vec<u32>)> {
    let [mut kinds, mut contours, mut instructions, mut point_kinds, mut point_values, mut boxes, mut raw] = streams;
    let mut letters = Vec::with_capacity(size);
    let mut lengths = Vec::with_capacity(kinds.data.len());
    let mut points = Points::default();
    let mut sizes = Vec::new();
    while let Some(kind) = kinds.u8() {
        let start = letters.len();
        match kind {
            EMPTY => {}
            RAW => {
                let size = raw.u32()?;
                letters.extend(raw.take(size)?);
            }
            _ => {
                let own_box = if kind & OWN_BOX != 0 { Some(boxes.take(8)?) } else { None };
                sizes.clear();
                points.clear();
                for _ in 0..contours.count()? {
                    let size = contours.count()?;
                    sizes.push(size);
                    for _ in 0..size {
                        let (on, x, y) = take_point(&mut point_kinds, &mut point_values)?;
                        points.add(on, x, y, kind & LONG_255 != 0);
                    }
                }
                let length = instructions.count()?;
                let program = instructions.take(length)?;
                write_letter(&mut letters, &sizes, program, &points, kind & 3, own_box);
                letters.resize(letters.len().next_multiple_of(align), 0);
            }
        }
        lengths.push((letters.len() - start) as u32);
    }
    (letters.len() == size).then_some((letters, lengths))
}

#[cfg(test)]
mod tests;
