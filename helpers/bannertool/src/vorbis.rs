//! Safe, in-memory Ogg/Vorbis decoder translated from the format operations in
//! stb_vorbis.c (Sean Barrett and contributors; see STB-LICENSE.txt).
//! Supports floor 1, residues 0/1/2, mappings 0 and mono/stereo coupling.
//! Seeking, chained streams and floor 0 are deliberately not implemented.
use crate::audio::PcmAudio;
use crate::vorbis_db::INVERSE_DB;
use anyhow::{Context, Result, ensure};
use std::{error::Error, f64::consts::PI, fmt};

#[derive(Debug)]
struct EndOfPacket;
impl fmt::Display for EndOfPacket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Truncated Vorbis packet")
    }
}
impl Error for EndOfPacket {}
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn read(&mut self, n: u32) -> Result<u32> {
        ensure!(n <= 32, "Invalid Vorbis bit width");
        if self.at + n as usize > self.bytes.len() * 8 {
            return Err(EndOfPacket.into());
        }
        let mut value = 0;
        for i in 0..n {
            value |= u32::from((self.bytes[self.at / 8] >> (self.at % 8)) & 1) << i;
            self.at += 1;
        }
        Ok(value)
    }
    fn flag(&mut self) -> Result<bool> {
        Ok(self.read(1)? != 0)
    }
}
fn ilog(n: usize) -> u32 {
    usize::BITS - n.leading_zeros()
}
#[derive(Default)]
struct Node {
    child: [Option<usize>; 2],
    symbol: Option<usize>,
}
struct Codebook {
    dimensions: usize,
    nodes: Vec<Node>,
    vectors: Option<Vec<f32>>,
}
impl Codebook {
    fn parse(bits: &mut Bits<'_>) -> Result<Self> {
        ensure!(bits.read(24)? == 0x564342, "Invalid Vorbis codebook sync");
        let dimensions = bits.read(16)? as usize;
        let entries = bits.read(24)? as usize;
        ensure!(
            dimensions > 0 && dimensions <= 256 && entries > 0 && entries <= 262144,
            "Vorbis codebook dimensions/entries exceed limits"
        );
        let mut lengths = vec![0u8; entries];
        if bits.flag()? {
            let mut length = bits.read(5)? + 1;
            let mut at = 0;
            while at < entries {
                ensure!(length <= 32, "Vorbis codeword is too long");
                let count = bits.read(ilog(entries - at))? as usize;
                ensure!(count <= entries - at, "Invalid ordered codebook run");
                lengths[at..at + count].fill(length as u8);
                at += count;
                length += 1;
            }
        } else {
            let sparse = bits.flag()?;
            for length in &mut lengths {
                if !sparse || bits.flag()? {
                    *length = (bits.read(5)? + 1) as u8;
                    ensure!(*length <= 32, "Vorbis codeword is too long");
                }
            }
        }
        let mut nodes = vec![Node::default()];
        let mut available = [0u32; 33];
        if let Some(first) = lengths.iter().position(|n| *n > 0) {
            insert_word(&mut nodes, 0, lengths[first], first)?;
            for (i, a) in available
                .iter_mut()
                .enumerate()
                .take(lengths[first] as usize + 1)
                .skip(1)
            {
                *a = 1u32 << (32 - i);
            }
            for (symbol, &length) in lengths.iter().enumerate().skip(first + 1) {
                if length == 0 {
                    continue;
                }
                let mut level = length as usize;
                while level > 0 && available[level] == 0 {
                    level -= 1;
                }
                ensure!(level > 0, "Oversubscribed Vorbis codebook");
                let code = available[level];
                available[level] = 0;
                insert_word(&mut nodes, code.reverse_bits(), length, symbol)?;
                for depth in ((level + 1)..=length as usize).rev() {
                    ensure!(available[depth] == 0, "Invalid Vorbis Huffman tree");
                    available[depth] = code + (1u32 << (32 - depth));
                }
            }
        }
        let lookup = bits.read(4)?;
        ensure!(lookup <= 2, "Unsupported Vorbis codebook lookup");
        let vectors = if lookup == 0 {
            None
        } else {
            let minimum = unpack_float(bits.read(32)?);
            let delta = unpack_float(bits.read(32)?);
            ensure!(
                minimum.is_finite() && delta.is_finite(),
                "Nonfinite Vorbis codebook values"
            );
            let value_bits = bits.read(4)? + 1;
            let sequence = bits.flag()?;
            let total = entries
                .checked_mul(dimensions)
                .context("Vorbis codebook size overflow")?;
            ensure!(
                total <= 4 * 1024 * 1024,
                "Vorbis codebook vector table exceeds limits"
            );
            let count = if lookup == 1 {
                lookup1(entries, dimensions)
            } else {
                total
            };
            ensure!(count > 0, "Invalid Vorbis codebook lookup size");
            let mut multiplicands = Vec::with_capacity(count);
            for _ in 0..count {
                multiplicands.push(bits.read(value_bits)? as f32);
            }
            let mut values = vec![0.; total];
            for entry in 0..entries {
                let mut divisor = 1;
                let mut last = 0.;
                for dim in 0..dimensions {
                    let index = if lookup == 1 {
                        entry / divisor % count
                    } else {
                        entry * dimensions + dim
                    };
                    let value = multiplicands[index] * delta + minimum + last;
                    ensure!(value.is_finite(), "Nonfinite Vorbis vector");
                    values[entry * dimensions + dim] = value;
                    if sequence {
                        last = value;
                    }
                    if lookup == 1 && dim + 1 < dimensions {
                        divisor = divisor
                            .checked_mul(count)
                            .context("Vorbis codebook divisor overflow")?;
                    }
                }
            }
            Some(values)
        };
        Ok(Self {
            dimensions,
            nodes,
            vectors,
        })
    }
    fn scalar(&self, bits: &mut Bits<'_>) -> Result<usize> {
        let mut node = 0;
        for _ in 0..32 {
            if let Some(symbol) = self.nodes[node].symbol {
                return Ok(symbol);
            }
            let bit = bits.read(1)? as usize;
            node = self.nodes[node].child[bit].context("Invalid Vorbis Huffman codeword")?;
        }
        self.nodes[node]
            .symbol
            .context("Vorbis Huffman codeword exceeds 32 bits")
    }
    fn vector<'b>(&'b self, bits: &mut Bits<'_>) -> Result<&'b [f32]> {
        let vectors = self
            .vectors
            .as_ref()
            .context("Scalar-only Vorbis book used for a vector")?;
        let symbol = self.scalar(bits)?;
        Ok(&vectors[symbol * self.dimensions..(symbol + 1) * self.dimensions])
    }
}
fn insert_word(nodes: &mut Vec<Node>, word: u32, length: u8, symbol: usize) -> Result<()> {
    let mut at = 0;
    for i in 0..length {
        ensure!(nodes[at].symbol.is_none(), "Invalid Vorbis codebook prefix");
        let bit = ((word >> i) & 1) as usize;
        at = if let Some(next) = nodes[at].child[bit] {
            next
        } else {
            let next = nodes.len();
            ensure!(
                next <= 2 * 1024 * 1024,
                "Vorbis Huffman table exceeds limits"
            );
            nodes.push(Node::default());
            nodes[at].child[bit] = Some(next);
            next
        };
    }
    ensure!(
        nodes[at].symbol.is_none() && nodes[at].child == [None, None],
        "Duplicate Vorbis codeword"
    );
    nodes[at].symbol = Some(symbol);
    Ok(())
}
fn unpack_float(value: u32) -> f32 {
    let mantissa = (value & 0x1fffff) as f64 * if value & 0x80000000 == 0 { 1. } else { -1. };
    (mantissa * 2f64.powi(((value >> 21) & 0x3ff) as i32 - 788)) as f32
}
fn lookup1(entries: usize, dimensions: usize) -> usize {
    let mut value = (entries as f64).powf(1. / dimensions as f64).floor() as usize;
    while pow_le(value + 1, dimensions, entries) {
        value += 1;
    }
    while !pow_le(value, dimensions, entries) {
        value -= 1;
    }
    value
}
fn pow_le(base: usize, exponent: usize, limit: usize) -> bool {
    let mut value = 1usize;
    for _ in 0..exponent {
        let Some(next) = value.checked_mul(base) else {
            return false;
        };
        if next > limit {
            return false;
        }
        value = next;
    }
    true
}

struct FloorClass {
    dimensions: usize,
    subclass_bits: u32,
    master: usize,
    books: Vec<Option<usize>>,
}
struct Floor {
    partitions: Vec<usize>,
    classes: Vec<FloorClass>,
    multiplier: i32,
    xs: Vec<i32>,
    sorted: Vec<usize>,
    neighbors: Vec<(usize, usize)>,
}
impl Floor {
    fn parse(bits: &mut Bits<'_>, book_count: usize) -> Result<Self> {
        let kind = bits.read(16)?;
        ensure!(
            kind == 1,
            "Vorbis floor {kind} is unsupported (upstream stb_vorbis also requires floor 1)"
        );
        let count = bits.read(5)? as usize;
        let mut partitions = Vec::new();
        for _ in 0..count {
            partitions.push(bits.read(4)? as usize);
        }
        let classes_count = partitions.iter().max().map(|n| n + 1).unwrap_or(0);
        let mut classes = Vec::new();
        for _ in 0..classes_count {
            let dimensions = bits.read(3)? as usize + 1;
            let subclass_bits = bits.read(2)?;
            let master = if subclass_bits > 0 {
                bits.read(8)? as usize
            } else {
                0
            };
            ensure!(master < book_count, "Invalid floor master codebook");
            let mut books = Vec::new();
            for _ in 0..1usize << subclass_bits {
                let book = bits.read(8)? as usize;
                ensure!(book <= book_count, "Invalid floor subclass codebook");
                books.push(book.checked_sub(1));
            }
            classes.push(FloorClass {
                dimensions,
                subclass_bits,
                master,
                books,
            });
        }
        let multiplier = bits.read(2)? as i32 + 1;
        let range_bits = bits.read(4)?;
        let mut xs = vec![0, 1 << range_bits];
        for &partition in &partitions {
            for _ in 0..classes[partition].dimensions {
                xs.push(bits.read(range_bits)? as i32);
            }
        }
        ensure!(xs.len() <= 250, "Vorbis floor has too many points");
        let mut sorted: Vec<_> = (0..xs.len()).collect();
        sorted.sort_by_key(|i| xs[*i]);
        ensure!(
            sorted.windows(2).all(|w| xs[w[0]] != xs[w[1]]),
            "Duplicate Vorbis floor X point"
        );
        let mut neighbors = vec![(0, 1); xs.len()];
        for i in 2..xs.len() {
            let low = (0..i)
                .filter(|j| xs[*j] < xs[i])
                .max_by_key(|j| xs[*j])
                .context("Invalid floor low point")?;
            let high = (0..i)
                .filter(|j| xs[*j] > xs[i])
                .min_by_key(|j| xs[*j])
                .context("Invalid floor high point")?;
            neighbors[i] = (low, high);
        }
        Ok(Self {
            partitions,
            classes,
            multiplier,
            xs,
            sorted,
            neighbors,
        })
    }
    fn decode(&self, bits: &mut Bits<'_>, books: &[Codebook]) -> Result<Option<Vec<i32>>> {
        if !bits.flag()? {
            return Ok(None);
        }
        let range = [256, 128, 86, 64][self.multiplier as usize - 1];
        let mut ys = Vec::with_capacity(self.xs.len());
        ys.push(bits.read(ilog(range as usize - 1))? as i32);
        ys.push(bits.read(ilog(range as usize - 1))? as i32);
        ensure!(
            ys.iter().all(|y| *y < range),
            "Vorbis floor Y point is out of range"
        );
        for &partition in &self.partitions {
            let class = &self.classes[partition];
            let mut selection = if class.subclass_bits > 0 {
                books[class.master].scalar(bits)?
            } else {
                0
            };
            for _ in 0..class.dimensions {
                let book = class.books[selection & ((1 << class.subclass_bits) - 1)];
                selection >>= class.subclass_bits;
                ys.push(if let Some(book) = book {
                    books[book].scalar(bits)? as i32
                } else {
                    0
                });
            }
        }
        let mut enabled = vec![false; ys.len()];
        enabled[0] = true;
        enabled[1] = true;
        for i in 2..ys.len() {
            let (low, high) = self.neighbors[i];
            let dy = ys[high] - ys[low];
            let offset = dy.abs() * (self.xs[i] - self.xs[low]) / (self.xs[high] - self.xs[low]);
            let predicted = ys[low] + if dy < 0 { -offset } else { offset };
            let value = ys[i];
            let high_room = range - predicted;
            let low_room = predicted;
            let room = 2 * high_room.min(low_room);
            if value != 0 {
                enabled[i] = true;
                enabled[low] = true;
                enabled[high] = true;
                ys[i] = if value >= room {
                    if high_room > low_room {
                        value - low_room + predicted
                    } else {
                        predicted - value + high_room - 1
                    }
                } else if value & 1 != 0 {
                    predicted - ((value + 1) >> 1)
                } else {
                    predicted + (value >> 1)
                };
            } else {
                ys[i] = predicted;
            }
            ensure!(
                ys[i] >= 0 && ys[i] < range,
                "Vorbis floor Y point is out of range"
            );
        }
        for (y, enabled) in ys.iter_mut().zip(enabled) {
            if !enabled {
                *y = -1;
            }
        }
        Ok(Some(ys))
    }
    fn apply(&self, spectrum: &mut [f32], ys: &[i32]) -> Result<()> {
        let mut lx = 0;
        let mut ly = ys[0] * self.multiplier;
        for &i in self.sorted.iter().skip(1) {
            if ys[i] >= 0 {
                let hx = self.xs[i];
                let hy = ys[i] * self.multiplier;
                draw_line(spectrum, lx, ly, hx, hy)?;
                lx = hx;
                ly = hy;
            }
        }
        ensure!((0..256).contains(&ly), "Vorbis floor gain is out of range");
        for sample in spectrum.iter_mut().skip(lx as usize) {
            *sample *= INVERSE_DB[ly as usize];
        }
        Ok(())
    }
}
fn draw_line(out: &mut [f32], x0: i32, y0: i32, x1: i32, y1: i32) -> Result<()> {
    let dx = x1 - x0;
    ensure!(dx > 0, "Invalid Vorbis floor segment");
    let dy = y1 - y0;
    let base = dy / dx;
    let step = base + if dy < 0 { -1 } else { 1 };
    let delta = dy.abs() - base.abs() * dx;
    let mut error = 0;
    let mut y = y0;
    for x in x0..x1.min(out.len() as i32) {
        if x > x0 {
            error += delta;
            if error >= dx {
                error -= dx;
                y += step;
            } else {
                y += base;
            }
        }
        ensure!((0..256).contains(&y), "Vorbis floor gain is out of range");
        out[x as usize] *= INVERSE_DB[y as usize];
    }
    Ok(())
}

struct Residue {
    kind: u32,
    begin: usize,
    end: usize,
    partition: usize,
    classes: usize,
    classbook: usize,
    books: Vec<[Option<usize>; 8]>,
}
impl Residue {
    fn parse(bits: &mut Bits<'_>, book_count: usize) -> Result<Self> {
        let kind = bits.read(16)?;
        ensure!(kind <= 2, "Unsupported Vorbis residue");
        let begin = bits.read(24)? as usize;
        let end = bits.read(24)? as usize;
        ensure!(begin <= end, "Invalid Vorbis residue range");
        let partition = bits.read(24)? as usize + 1;
        let classes = bits.read(6)? as usize + 1;
        let classbook = bits.read(8)? as usize;
        ensure!(classbook < book_count, "Invalid residue classbook");
        let mut cascades = Vec::new();
        for _ in 0..classes {
            let low = bits.read(3)?;
            let high = if bits.flag()? { bits.read(5)? } else { 0 };
            cascades.push(low | high << 3);
        }
        let mut books = vec![[None; 8]; classes];
        for (class, cascade) in cascades.into_iter().enumerate() {
            for (pass, slot) in books[class].iter_mut().enumerate() {
                if cascade & (1 << pass) != 0 {
                    let book = bits.read(8)? as usize;
                    ensure!(book < book_count, "Invalid residue vector codebook");
                    *slot = Some(book);
                }
            }
        }
        Ok(Self {
            kind,
            begin,
            end,
            partition,
            classes,
            classbook,
            books,
        })
    }
    fn decode(
        &self,
        bits: &mut Bits<'_>,
        books: &[Codebook],
        channels: &[usize],
        skip: &[bool],
        spectra: &mut [Vec<f32>],
    ) -> Result<()> {
        let result = self.decode_inner(bits, books, channels, skip, spectra);
        // The Vorbis specification permits the residue vector stream to end at
        // packet EOF; the unrepresented tail is zero, matching stb_vorbis.
        match result {
            Err(error) if error.downcast_ref::<EndOfPacket>().is_some() => Ok(()),
            other => other,
        }
    }
    fn decode_inner(
        &self,
        bits: &mut Bits<'_>,
        books: &[Codebook],
        channels: &[usize],
        skip: &[bool],
        spectra: &mut [Vec<f32>],
    ) -> Result<()> {
        let n = spectra[0].len();
        let channel_count = channels.len();
        if channel_count == 0 || channels.iter().all(|i| skip[*i]) {
            return Ok(());
        }
        let interleaved = self.kind == 2;
        let actual = if interleaved { n * channel_count } else { n };
        let begin = self.begin.min(actual);
        let end = self.end.min(actual);
        let partitions = (end - begin) / self.partition;
        let classwords = books[self.classbook].dimensions;
        let decoded_channels = if interleaved { 1 } else { channel_count };
        let mut classes = vec![vec![0usize; partitions + classwords]; decoded_channels];
        for pass in 0..8 {
            let mut at = 0;
            while at < partitions {
                if pass == 0 {
                    for c in 0..decoded_channels {
                        if !interleaved && skip[channels[c]] {
                            continue;
                        }
                        let mut value = books[self.classbook].scalar(bits)?;
                        for j in (0..classwords).rev() {
                            classes[c][at + j] = value % self.classes;
                            value /= self.classes;
                        }
                    }
                }
                for _ in 0..classwords {
                    if at == partitions {
                        break;
                    }
                    for c in 0..decoded_channels {
                        if !interleaved && skip[channels[c]] {
                            continue;
                        }
                        let Some(book) = self.books[classes[c][at]][pass] else {
                            continue;
                        };
                        let book = &books[book];
                        let start = begin + at * self.partition;
                        if self.kind == 0 {
                            let step = self.partition / book.dimensions;
                            for k in 0..step {
                                let vector = book.vector(bits)?;
                                for (j, value) in vector.iter().enumerate() {
                                    let dest = start + k + j * step;
                                    if dest < n {
                                        spectra[channels[c]][dest] += value;
                                    }
                                }
                            }
                        } else {
                            let mut k = 0;
                            while k < self.partition {
                                let vector = book.vector(bits)?;
                                for value in vector.iter().take(self.partition - k) {
                                    let dest = start + k;
                                    if interleaved {
                                        if dest < actual {
                                            spectra[channels[dest % channel_count]]
                                                [dest / channel_count] += value;
                                        }
                                    } else if dest < n {
                                        spectra[channels[c]][dest] += value;
                                    }
                                    k += 1;
                                }
                            }
                        }
                    }
                    at += 1;
                }
            }
        }
        Ok(())
    }
}
struct Mapping {
    coupling: Vec<(usize, usize)>,
    mux: Vec<usize>,
    submaps: Vec<(usize, usize)>,
}
struct Mode {
    long: bool,
    mapping: usize,
}
struct Setup {
    books: Vec<Codebook>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    mappings: Vec<Mapping>,
    modes: Vec<Mode>,
}
impl Setup {
    fn parse(packet: &[u8], channels: usize) -> Result<Self> {
        ensure!(
            packet.get(..7) == Some(b"\x05vorbis"),
            "Missing Vorbis setup header"
        );
        let mut bits = Bits::new(&packet[7..]);
        let count = bits.read(8)? + 1;
        let mut books = Vec::new();
        let mut total = 0;
        for _ in 0..count {
            let book = Codebook::parse(&mut bits)?;
            total += book.vectors.as_ref().map(Vec::len).unwrap_or(0) * std::mem::size_of::<f32>()
                + book.nodes.len() * std::mem::size_of::<Node>();
            ensure!(
                total <= 64 * 1024 * 1024,
                "Vorbis setup exceeds memory limits"
            );
            books.push(book);
        }
        let times = bits.read(6)? + 1;
        for _ in 0..times {
            ensure!(bits.read(16)? == 0, "Unsupported Vorbis time transform");
        }
        let count = bits.read(6)? + 1;
        let mut floors = Vec::new();
        for _ in 0..count {
            floors.push(Floor::parse(&mut bits, books.len())?);
        }
        let count = bits.read(6)? + 1;
        let mut residues = Vec::new();
        for _ in 0..count {
            residues.push(Residue::parse(&mut bits, books.len())?);
        }
        let count = bits.read(6)? + 1;
        let mut mappings = Vec::new();
        for _ in 0..count {
            ensure!(bits.read(16)? == 0, "Unsupported Vorbis mapping type");
            let count = if bits.flag()? {
                bits.read(4)? as usize + 1
            } else {
                1
            };
            let mut coupling = Vec::new();
            if bits.flag()? {
                let steps = bits.read(8)? as usize + 1;
                ensure!(steps <= 256, "Too many Vorbis coupling steps");
                for _ in 0..steps {
                    let mag = bits.read(ilog(channels - 1))? as usize;
                    let angle = bits.read(ilog(channels - 1))? as usize;
                    ensure!(
                        mag < channels && angle < channels && mag != angle,
                        "Invalid Vorbis coupling"
                    );
                    coupling.push((mag, angle));
                }
            }
            ensure!(bits.read(2)? == 0, "Nonzero Vorbis mapping reserved bits");
            let mut mux = vec![0; channels];
            if count > 1 {
                for m in &mut mux {
                    *m = bits.read(4)? as usize;
                    ensure!(*m < count, "Invalid Vorbis submap selection");
                }
            }
            let mut submaps = Vec::new();
            for _ in 0..count {
                bits.read(8)?;
                let floor = bits.read(8)? as usize;
                let residue = bits.read(8)? as usize;
                ensure!(
                    floor < floors.len() && residue < residues.len(),
                    "Invalid Vorbis submap reference"
                );
                submaps.push((floor, residue));
            }
            mappings.push(Mapping {
                coupling,
                mux,
                submaps,
            });
        }
        let count = bits.read(6)? + 1;
        let mut modes = Vec::new();
        for _ in 0..count {
            let long = bits.flag()?;
            ensure!(
                bits.read(16)? == 0 && bits.read(16)? == 0,
                "Unsupported Vorbis mode transform"
            );
            let mapping = bits.read(8)? as usize;
            ensure!(mapping < mappings.len(), "Invalid Vorbis mode mapping");
            modes.push(Mode { long, mapping });
        }
        ensure!(bits.flag()?, "Missing Vorbis setup framing bit");
        Ok(Self {
            books,
            floors,
            residues,
            mappings,
            modes,
        })
    }
}

pub fn decode(bytes: &[u8]) -> Result<PcmAudio> {
    let (packets, granule) = packets(bytes)?;
    ensure!(packets.len() >= 4, "Ogg/Vorbis stream has no audio packets");
    let id = &packets[0];
    ensure!(
        id.len() >= 30 && id.get(..7) == Some(b"\x01vorbis"),
        "Missing Vorbis identification header"
    );
    ensure!(
        u32::from_le_bytes(id[7..11].try_into()?) == 0,
        "Unsupported Vorbis version"
    );
    let channels = id[11] as usize;
    ensure!(
        (1..=2).contains(&channels),
        "This Vorbis decoder supports mono or stereo audio"
    );
    let sample_rate = u32::from_le_bytes(id[12..16].try_into()?);
    ensure!(
        (1..=384000).contains(&sample_rate),
        "Invalid Vorbis sample rate"
    );
    let short_exp = id[28] & 15;
    let long_exp = id[28] >> 4;
    ensure!(
        (6..=13).contains(&short_exp) && (short_exp..=13).contains(&long_exp) && id[29] & 1 != 0,
        "Invalid Vorbis block sizes/framing"
    );
    let short = 1usize << short_exp;
    let long = 1usize << long_exp;
    ensure!(
        packets[1].get(..7) == Some(b"\x03vorbis"),
        "Missing Vorbis comment header"
    );
    let setup = Setup::parse(&packets[2], channels)?;
    let mut output = Vec::<i16>::new();
    let mut previous: Vec<Vec<f32>> = vec![vec![]; channels];
    let mut first = true;
    let mut deferred = 0;
    for packet in packets.iter().skip(3) {
        let mut bits = Bits::new(packet);
        ensure!(!bits.flag()?, "Unexpected non-audio Vorbis packet");
        let mode = bits.read(ilog(setup.modes.len() - 1))? as usize;
        let mode = setup.modes.get(mode).context("Invalid Vorbis audio mode")?;
        let (prev_long, next_long) = if mode.long {
            (bits.flag()?, bits.flag()?)
        } else {
            (false, false)
        };
        let n = if mode.long { long } else { short };
        let half = n / 2;
        let (left, left_end) = if mode.long && !prev_long {
            ((n - short) / 4, (n + short) / 4)
        } else {
            (0, half)
        };
        let (right, right_end) = if mode.long && !next_long {
            ((3 * n - short) / 4, (3 * n + short) / 4)
        } else {
            (half, n)
        };
        let mapping = &setup.mappings[mode.mapping];
        let mut floor_data = Vec::new();
        for c in 0..channels {
            let floor = &setup.floors[mapping.submaps[mapping.mux[c]].0];
            floor_data.push(floor.decode(&mut bits, &setup.books)?);
        }
        let mut skip: Vec<_> = floor_data.iter().map(Option::is_none).collect();
        for &(mag, angle) in &mapping.coupling {
            if !skip[mag] || !skip[angle] {
                skip[mag] = false;
                skip[angle] = false;
            }
        }
        let mut spectra = vec![vec![0f32; half]; channels];
        for (submap, &(_, residue)) in mapping.submaps.iter().enumerate() {
            let selected: Vec<_> = (0..channels)
                .filter(|c| mapping.mux[*c] == submap)
                .collect();
            setup.residues[residue].decode(
                &mut bits,
                &setup.books,
                &selected,
                &skip,
                &mut spectra,
            )?;
        }
        for &(mag, angle) in mapping.coupling.iter().rev() {
            let (magnitude, angle) = if mag < angle {
                let (left, right) = spectra.split_at_mut(angle);
                (&mut left[mag], &mut right[0])
            } else {
                let (left, right) = spectra.split_at_mut(mag);
                (&mut right[0], &mut left[angle])
            };
            for (m, a) in magnitude.iter_mut().zip(angle.iter_mut()) {
                let (old_m, old_a) = (*m, *a);
                let (new_m, new_a) = if old_m > 0. {
                    if old_a > 0. {
                        (old_m, old_m - old_a)
                    } else {
                        (old_m + old_a, old_m)
                    }
                } else if old_a > 0. {
                    (old_m, old_m + old_a)
                } else {
                    (old_m - old_a, old_m)
                };
                *m = new_m;
                *a = new_a;
            }
        }
        for c in 0..channels {
            if let Some(ys) = &floor_data[c] {
                setup.floors[mapping.submaps[mapping.mux[c]].0].apply(&mut spectra[c], ys)?;
            } else {
                spectra[c].fill(0.);
            }
        }
        let mut frames = Vec::new();
        for spectrum in spectra {
            frames.push(imdct(&spectrum));
        }
        if !first {
            ensure!(
                previous[0].len() == left_end - left,
                "Inconsistent Vorbis overlap windows"
            );
            let count = previous[0].len();
            for c in 0..channels {
                for j in 0..count {
                    frames[c][left + j] = frames[c][left + j] * window(j, count)
                        + previous[c][j] * window(count - 1 - j, count);
                }
            }
            let discard = deferred.min(right - left);
            deferred -= discard;
            ensure!(
                output.len() + (right - left - discard) * channels <= 32 * 1024 * 1024,
                "Decoded Vorbis audio exceeds 64 MiB"
            );
            for i in left + discard..right {
                for channel in &frames {
                    output.push(
                        (f64::from(channel[i]) * 32768.)
                            .round()
                            .clamp(-32768., 32767.) as i16,
                    );
                }
            }
        } else {
            first = false;
            deferred = n - right_end;
        }
        for c in 0..channels {
            previous[c] = frames[c][right..right_end].to_vec();
        }
    }
    let wanted: usize = granule
        .try_into()
        .context("Vorbis sample count exceeds address space")?;
    ensure!(
        wanted <= output.len() / channels,
        "Vorbis granule position exceeds decoded audio"
    );
    output.truncate(wanted * channels);
    let interleaved = output.into_iter().flat_map(i16::to_le_bytes).collect();
    Ok(PcmAudio {
        channels: channels as u16,
        sample_rate,
        bits_per_sample: 16,
        interleaved,
    })
}
fn imdct(spectrum: &[f32]) -> Vec<f32> {
    let n = spectrum.len() * 2;
    let mut output = vec![0.; n];
    if spectrum.iter().all(|x| *x == 0.) {
        return output;
    }
    for (i, sample) in output.iter_mut().enumerate() {
        let theta = PI / spectrum.len() as f64 * (i as f64 + 0.5 + spectrum.len() as f64 / 2.);
        let (sin_step, cos_step) = theta.sin_cos();
        let (mut sin, mut cos) = (theta * 0.5).sin_cos();
        let mut sum = 0.;
        for &value in spectrum {
            sum += value as f64 * cos;
            let next_cos = cos * cos_step - sin * sin_step;
            sin = sin * cos_step + cos * sin_step;
            cos = next_cos;
        }
        *sample = sum as f32;
    }
    output
}
fn window(i: usize, count: usize) -> f32 {
    let inside = (PI * (i as f64 + 0.5) / (count * 2) as f64).sin();
    (PI * 0.5 * inside * inside).sin() as f32
}

fn packets(bytes: &[u8]) -> Result<(Vec<Vec<u8>>, u64)> {
    ensure!(bytes.len() <= 64 * 1024 * 1024, "Ogg input exceeds 64 MiB");
    let mut at = 0;
    let mut serial = None;
    let mut sequence = 0;
    let mut current = Vec::new();
    let mut out = Vec::new();
    let mut final_granule = None;
    let mut eos = false;
    while at < bytes.len() {
        ensure!(!eos, "Chained Ogg streams are unsupported");
        let header = bytes
            .get(at..at + 27)
            .context("Truncated Ogg page header")?;
        ensure!(
            &header[..4] == b"OggS" && header[4] == 0,
            "Invalid Ogg capture/version"
        );
        let flags = header[5];
        ensure!(flags & !7 == 0, "Invalid Ogg page flags");
        let page_serial = u32::from_le_bytes(header[14..18].try_into()?);
        let page_sequence = u32::from_le_bytes(header[18..22].try_into()?);
        if let Some(serial) = serial {
            ensure!(
                page_serial == serial && page_sequence == sequence,
                "Multiplexed/discontinuous Ogg streams are unsupported"
            );
        } else {
            ensure!(flags & 2 != 0, "Missing Ogg beginning-of-stream page");
            serial = Some(page_serial);
            sequence = page_sequence;
        }
        sequence = sequence.wrapping_add(1);
        ensure!(
            (flags & 1 != 0) != current.is_empty(),
            "Invalid Ogg packet continuation"
        );
        let count = header[26] as usize;
        let laces = bytes
            .get(at + 27..at + 27 + count)
            .context("Truncated Ogg segment table")?;
        let payload_size: usize = laces.iter().map(|x| *x as usize).sum();
        let end = at + 27 + count + payload_size;
        let page = bytes.get(at..end).context("Truncated Ogg page payload")?;
        let expected = u32::from_le_bytes(header[22..26].try_into()?);
        ensure!(ogg_crc(page) == expected, "Ogg page checksum mismatch");
        let mut payload = at + 27 + count;
        for &lace in laces {
            let length = lace as usize;
            current.extend_from_slice(&bytes[payload..payload + length]);
            payload += length;
            ensure!(
                current.len() <= 16 * 1024 * 1024,
                "Vorbis packet exceeds limits"
            );
            if lace < 255 {
                out.push(std::mem::take(&mut current));
                ensure!(out.len() <= 1_000_000, "Too many Vorbis packets");
            }
        }
        if flags & 4 != 0 {
            ensure!(current.is_empty(), "Truncated final Ogg packet");
            let granule = u64::from_le_bytes(header[6..14].try_into()?);
            ensure!(granule != u64::MAX, "Missing final Ogg granule position");
            final_granule = Some(granule);
            eos = true;
        }
        at = end;
    }
    ensure!(current.is_empty(), "Truncated Ogg packet");
    Ok((out, final_granule.context("Missing final Ogg page")?))
}
fn ogg_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for (i, &byte) in bytes.iter().enumerate() {
        crc ^= u32::from(if (22..26).contains(&i) { 0 } else { byte }) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_multiplier_three_uses_seven_bit_initial_values() {
        let floor = Floor {
            partitions: vec![],
            classes: vec![],
            multiplier: 3,
            xs: vec![0, 256],
            sorted: vec![0, 1],
            neighbors: vec![(0, 1); 2],
        };
        let encoded = (1u16 | (80 << 1) | (70 << 8)).to_le_bytes();
        assert_eq!(
            floor.decode(&mut Bits::new(&encoded), &[]).unwrap(),
            Some(vec![80, 70])
        );
        let invalid = (1u16 | (127 << 1)).to_le_bytes();
        assert!(floor.decode(&mut Bits::new(&invalid), &[]).is_err());
    }
}
