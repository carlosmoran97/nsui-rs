//! Rust translation of CTRTool's unencrypted container inspection/extraction path.
//! Format layouts follow Project_CTR/ctrtool and MIT-licensed libnintendo-n3ds.
//! No production subprocess, FFI, key download, or native-code build is used.
use anyhow::{Context, Result, bail, ensure};
use num_bigint::BigUint;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
pub const HELP: &str = "ctrtool-rs — pure Rust unencrypted 3DS inspector/extractor\n\
Usage: ctrtool [options] FILE\n\
  -t, --intype TYPE   cia|ncch|exefs|romfs|exheader|tik|tmd\n\
  -y, --verify        Verify hashes and report embedded-cert RSA signatures\n\
  --strict-signatures Require valid embedded-cert signatures as well as hashes\n\
  -q, --quiet         Suppress normal info\n\
  -n, --ncch INDEX    Select CIA content index (default 0)\n\
  --contents PREFIX  Extract PREFIX.INDEX.CONTENTID (also --content)\n\
  --certs FILE --tik FILE --tmd FILE --footer FILE\n\
  --exheader FILE --logo FILE --plainrgn FILE --exefs FILE --romfs FILE\n\
  --exefsdir DIR --romfsdir DIR --listexefs --listromfs --decompresscode\n\
Options accept --name=value or --name value. Encrypted content, key operations,\n\
CCI/FIRM/CRR/LZSS and certificate-root trust verification are unsupported.\n";

fn span(data: &[u8], offset: usize, size: usize) -> Result<&[u8]> {
    data.get(
        offset
            ..offset
                .checked_add(size)
                .context("Container size overflow")?,
    )
    .context("Truncated container")
}
fn le16(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(span(data, offset, 2)?.try_into()?))
}
fn le32(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(span(data, offset, 4)?.try_into()?))
}
fn le64(data: &[u8], offset: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(span(data, offset, 8)?.try_into()?))
}
fn be16(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(span(data, offset, 2)?.try_into()?))
}
fn be32(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(span(data, offset, 4)?.try_into()?))
}
fn be64(data: &[u8], offset: usize) -> Result<u64> {
    Ok(u64::from_be_bytes(span(data, offset, 8)?.try_into()?))
}
fn align(n: usize, a: usize) -> Result<usize> {
    Ok(n.checked_add(a - 1)
        .context("Container alignment overflow")?
        & !(a - 1))
}
fn ascii(data: &[u8]) -> Result<String> {
    Ok(std::str::from_utf8(data.split(|b| *b == 0).next().unwrap_or_default())?.to_owned())
}
fn hash(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}
fn version(n: u16) -> String {
    format!("{}.{}.{} ({n})", (n >> 10) & 63, (n >> 4) & 63, n & 15)
}
fn signed_body(data: &[u8]) -> Result<usize> {
    match be32(data, 0)? {
        0x10000 | 0x10003 => Ok(0x240),
        0x10001 | 0x10004 => Ok(0x140),
        0x10002 | 0x10005 => Ok(0x80),
        _ => bail!("Unsupported ES signature type"),
    }
}

#[derive(Clone, Debug)]
pub struct ContentInfo {
    pub id: u32,
    pub index: u16,
    pub kind: u16,
    pub offset: usize,
    pub size: usize,
    pub sha256: [u8; 32],
}
#[derive(Clone, Debug)]
pub struct CiaInfo {
    pub title_id: u64,
    pub version: u16,
    pub contents: Vec<ContentInfo>,
    pub certificates: (usize, usize),
    pub ticket: (usize, usize),
    pub tmd: (usize, usize),
    pub footer: (usize, usize),
    pub signatures: Vec<SignatureStatus>,
}
#[derive(Clone, Debug)]
pub struct SignatureStatus {
    pub section: String,
    pub valid: bool,
    pub detail: String,
}
#[derive(Clone, Debug)]
pub struct TmdInfo {
    pub title_id: u64,
    pub version: u16,
    pub issuer: String,
    pub records: Vec<ContentInfo>,
    pub signed_length: usize,
    pub body: usize,
}
#[derive(Clone, Debug)]
pub struct TicketInfo {
    pub title_id: u64,
    pub version: u16,
    pub issuer: String,
    pub ticket_id: u64,
    pub device_id: u32,
    pub body: usize,
}
#[derive(Clone, Debug)]
pub struct NcchInfo {
    pub title_id: u64,
    pub program_id: u64,
    pub product_code: String,
    pub size: usize,
    pub sections: BTreeMap<String, (usize, usize)>,
}

pub fn inspect_tmd(data: &[u8], verify: bool) -> Result<TmdInfo> {
    let body = signed_body(data)?;
    span(data, body, 0xc4)?;
    let count = be16(data, body + 0x9e)? as usize;
    ensure!(count > 0, "TMD contains no content records");
    let info_start = body + 0xc4;
    let records_start = info_start + 64 * 0x24;
    span(data, records_start, count * 0x30)?;
    if verify {
        ensure!(
            hash(span(data, info_start, 64 * 0x24)?) == span(data, body + 0xa4, 32)?,
            "TMD content-info table SHA-256 mismatch"
        );
    }
    let mut records = Vec::with_capacity(count);
    let mut indices = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for i in 0..count {
        let start = records_start + i * 0x30;
        let index = be16(data, start + 4)?;
        let id = be32(data, start)?;
        ensure!(
            indices.insert(index) && ids.insert(id),
            "Duplicate TMD content index or ID"
        );
        records.push(ContentInfo {
            id,
            index,
            kind: be16(data, start + 6)?,
            offset: 0,
            size: usize::try_from(be64(data, start + 8)?)?,
            sha256: span(data, start + 16, 32)?.try_into()?,
        });
    }
    if verify {
        let mut covered = vec![false; count];
        for i in 0..64 {
            let start = info_start + i * 0x24;
            let first = be16(data, start)? as usize;
            let number = be16(data, start + 2)? as usize;
            if number == 0 {
                continue;
            }
            let end = first
                .checked_add(number)
                .context("TMD info range overflow")?;
            ensure!(end <= count, "TMD info range exceeds content count");
            ensure!(
                covered[first..end].iter().all(|v| !*v),
                "Overlapping TMD content-info groups"
            );
            covered[first..end].fill(true);
            ensure!(
                hash(span(data, records_start + first * 0x30, number * 0x30)?)
                    == span(data, start + 4, 32)?,
                "TMD content-record group SHA-256 mismatch"
            );
        }
        ensure!(
            covered.iter().all(|v| *v),
            "TMD content-info groups do not cover every record"
        );
    }
    Ok(TmdInfo {
        title_id: be64(data, body + 0x4c)?,
        version: be16(data, body + 0x9c)?,
        issuer: ascii(span(data, body, 64)?)?,
        records,
        signed_length: 0xc4,
        body,
    })
}
pub fn inspect_ticket(data: &[u8]) -> Result<TicketInfo> {
    let body = signed_body(data)?;
    span(data, body, 0x164)?;
    Ok(TicketInfo {
        title_id: be64(data, body + 0x9c)?,
        version: be16(data, body + 0xa6)?,
        issuer: ascii(span(data, body, 64)?)?,
        ticket_id: be64(data, body + 0x90)?,
        device_id: be32(data, body + 0x98)?,
        body,
    })
}

pub fn inspect_cia(data: &[u8], verify: bool) -> Result<CiaInfo> {
    ensure!(le32(data, 0)? == 0x2020, "Invalid CIA header size");
    span(data, 0, 0x2020)?;
    ensure!(
        le16(data, 4)? == 0 && [0, 0xff].contains(&le16(data, 6)?),
        "Unsupported CIA type/version"
    );
    let mut pos = 0x2020;
    let mut sections = Vec::new();
    for field in [8, 12, 16] {
        pos = align(pos, 64)?;
        let size = le32(data, field)? as usize;
        span(data, pos, size)?;
        sections.push((pos, size));
        pos = pos.checked_add(size).context("CIA size overflow")?;
    }
    let content_size = usize::try_from(le64(data, 24)?)?;
    pos = align(pos, 64)?;
    let content_start = pos;
    span(data, pos, content_size)?;
    let footer = (
        align(
            pos.checked_add(content_size).context("CIA size overflow")?,
            64,
        )?,
        le32(data, 20)? as usize,
    );
    if footer.1 > 0 {
        span(data, footer.0, footer.1)?;
    }
    let tmd = inspect_tmd(span(data, sections[2].0, sections[2].1)?, verify)?;
    let ticket = inspect_ticket(span(data, sections[1].0, sections[1].1)?)?;
    ensure!(
        tmd.title_id == ticket.title_id && tmd.version == ticket.version,
        "CIA ticket/TMD title ID or version mismatch"
    );
    let mut contents = Vec::new();
    let mut used = BTreeSet::new();
    for mut content in tmd.records {
        let enabled = data[0x20 + content.index as usize / 8] & (0x80 >> (content.index % 8)) != 0;
        if !enabled {
            continue;
        }
        ensure!(
            content.kind & 1 == 0,
            "Encrypted CIA content is unsupported"
        );
        content.offset = pos;
        let bytes = span(data, pos, content.size)?;
        if verify {
            ensure!(
                hash(bytes) == content.sha256,
                "CIA content {:04x} SHA-256 mismatch",
                content.index
            );
        }
        pos = pos
            .checked_add(content.size)
            .context("CIA content overflow")?;
        used.insert(content.index);
        contents.push(content);
    }
    ensure!(!contents.is_empty(), "CIA has no enabled content");
    ensure!(
        pos - content_start == content_size,
        "CIA header content size disagrees with TMD records"
    );
    for index in 0..65536usize {
        if data[0x20 + index / 8] & (0x80 >> (index % 8)) != 0 {
            ensure!(
                used.contains(&(index as u16)),
                "CIA enables content absent from TMD"
            );
        }
    }
    let mut signatures = Vec::new();
    if verify {
        let certs = certificates(span(data, sections[0].0, sections[0].1)?)?;
        ensure!(
            !certs.is_empty(),
            "CIA has no certificate chain for signature verification"
        );
        let tik_data = span(data, sections[1].0, sections[1].1)?;
        signatures.push(signature_status(
            "Ticket",
            verify_signature(
                tik_data,
                ticket.body,
                tik_data.len() - ticket.body,
                &ticket.issuer,
                &certs,
            ),
        ));
        signatures.push(signature_status(
            "TMD",
            verify_signature(
                span(data, sections[2].0, sections[2].1)?,
                tmd.body,
                tmd.signed_length,
                &tmd.issuer,
                &certs,
            ),
        ));
        for (name, cert) in &certs {
            if cert.issuer != "Root" {
                signatures.push(signature_status(
                    name,
                    verify_signature(
                        &cert.data,
                        cert.body,
                        cert.data.len() - cert.body,
                        &cert.issuer,
                        &certs,
                    ),
                ));
            }
        }
        for content in &contents {
            let b = span(data, content.offset, content.size)?;
            if b.get(0x100..0x104) == Some(b"NCCH") {
                let ncch = inspect_ncch(b, true)?;
                ensure!(
                    ncch.program_id == tmd.title_id,
                    "CIA TMD title ID differs from NCCH program ID"
                );
            }
        }
    }
    Ok(CiaInfo {
        title_id: tmd.title_id,
        version: tmd.version,
        contents,
        certificates: sections[0],
        ticket: sections[1],
        tmd: sections[2],
        footer,
        signatures,
    })
}

fn signature_status(section: &str, result: Result<()>) -> SignatureStatus {
    match result {
        Ok(()) => SignatureStatus {
            section: section.into(),
            valid: true,
            detail: "RSA SHA-256 valid for embedded public key".into(),
        },
        Err(error) => SignatureStatus {
            section: section.into(),
            valid: false,
            detail: error.to_string(),
        },
    }
}

pub fn inspect_ncch(data: &[u8], verify: bool) -> Result<NcchInfo> {
    ensure!(span(data, 0x100, 4)? == b"NCCH", "Invalid NCCH magic");
    span(data, 0, 0x200)?;
    let unit = 512usize
        .checked_shl(u32::from(data[0x18e]))
        .context("NCCH media-unit overflow")?;
    ensure!(
        unit <= 1024 * 1024,
        "NCCH media unit exceeds implementation limit"
    );
    let size = (le32(data, 0x104)? as usize)
        .checked_mul(unit)
        .context("NCCH size overflow")?;
    ensure!(
        size >= 0x200 && size <= data.len(),
        "NCCH declared size exceeds file"
    );
    ensure!(data[0x18f] & 4 != 0, "Encrypted NCCH is unsupported");
    let mut sections = BTreeMap::new();
    let exh = le32(data, 0x180)? as usize;
    ensure!(exh == 0 || exh == 0x400, "Unsupported NCCH exheader size");
    let mut occupied = vec![(0usize, 0x200usize)];
    if exh > 0 {
        span(data, 0x200, 0x800)?;
        sections.insert("exheader".into(), (0x200, 0x800));
        occupied.push((0x200, 0xa00));
        if verify {
            ensure!(
                hash(span(data, 0x200, exh)?) == span(data, 0x160, 32)?,
                "NCCH exheader SHA-256 mismatch"
            );
        }
    }
    for (name, off_field, size_field, hash_field, hash_size_field) in [
        ("plainrgn", 0x190, 0x194, None, None),
        ("logo", 0x198, 0x19c, Some(0x130), None),
        ("exefs", 0x1a0, 0x1a4, Some(0x1c0), Some(0x1a8)),
        ("romfs", 0x1b0, 0x1b4, Some(0x1e0), Some(0x1b8)),
    ] {
        let offset = (le32(data, off_field)? as usize)
            .checked_mul(unit)
            .context("NCCH offset overflow")?;
        let length = (le32(data, size_field)? as usize)
            .checked_mul(unit)
            .context("NCCH section overflow")?;
        if length == 0 {
            continue;
        }
        let end = offset
            .checked_add(length)
            .context("NCCH section overflow")?;
        ensure!(
            end <= size,
            "NCCH section extends beyond declared content size"
        );
        ensure!(
            !occupied.iter().any(|(s, e)| offset < *e && *s < end),
            "Overlapping NCCH sections"
        );
        occupied.push((offset, end));
        let bytes = span(data, offset, length)?;
        sections.insert(name.into(), (offset, length));
        if verify {
            if let Some(h) = hash_field {
                let hash_len = if let Some(field) = hash_size_field {
                    (le32(data, field)? as usize)
                        .checked_mul(unit)
                        .context("NCCH hash-region overflow")?
                } else {
                    length
                };
                ensure!(
                    hash_len > 0 && hash_len <= length,
                    "Invalid NCCH hash region"
                );
                ensure!(
                    hash(&bytes[..hash_len]) == span(data, h, 32)?,
                    "NCCH {name} superblock SHA-256 mismatch"
                );
            }
            if name == "exefs" {
                inspect_exefs(bytes, true)?;
            } else if name == "romfs" {
                nsui_3dstool::verify_romfs(bytes)?;
            }
        }
    }
    Ok(NcchInfo {
        title_id: le64(data, 0x108)?,
        program_id: le64(data, 0x118)?,
        product_code: ascii(span(data, 0x150, 16)?)?,
        size,
        sections,
    })
}

#[derive(Clone, Debug)]
pub struct ExeFsEntry {
    pub name: String,
    pub offset: usize,
    pub size: usize,
}
pub fn inspect_exefs(data: &[u8], verify: bool) -> Result<Vec<ExeFsEntry>> {
    span(data, 0, 0x200)?;
    let mut result = Vec::new();
    let mut names = BTreeSet::new();
    let mut ranges = Vec::new();
    for i in 0..10 {
        let record = i * 16;
        let name = ascii(span(data, record, 8)?)?;
        if name.is_empty() {
            continue;
        }
        safe_name(&name)?;
        ensure!(names.insert(name.clone()), "Duplicate ExeFS section name");
        let offset = 0x200usize
            .checked_add(le32(data, record + 8)? as usize)
            .context("ExeFS offset overflow")?;
        let size = le32(data, record + 12)? as usize;
        let end = offset.checked_add(size).context("ExeFS range overflow")?;
        ensure!(
            !ranges.iter().any(|(s, e)| offset < *e && *s < end),
            "Overlapping ExeFS sections"
        );
        ranges.push((offset, end));
        let bytes = span(data, offset, size)?;
        if verify {
            ensure!(
                hash(bytes) == span(data, 0x200 - (i + 1) * 32, 32)?,
                "ExeFS {name} SHA-256 mismatch"
            );
        }
        result.push(ExeFsEntry { name, offset, size });
    }
    Ok(result)
}

struct Certificate {
    issuer: String,
    modulus: BigUint,
    exponent: BigUint,
    key_size: usize,
    data: Vec<u8>,
    body: usize,
}
fn certificates(data: &[u8]) -> Result<BTreeMap<String, Certificate>> {
    let mut cursor = 0;
    let mut result = BTreeMap::new();
    while cursor < data.len() {
        let input = &data[cursor..];
        if input.iter().all(|b| *b == 0) {
            break;
        }
        let body = signed_body(input)?;
        span(input, body, 0x88)?;
        let key_type = be32(input, body + 0x40)?;
        let key_size = match key_type {
            0 => 512,
            1 => 256,
            2 => bail!("ECC certificate verification unsupported"),
            _ => bail!("Unknown certificate key type"),
        };
        let total = body + 0x88 + key_size + 4 + 0x34;
        let bytes = span(input, 0, total)?;
        let issuer = ascii(span(bytes, body, 64)?)?;
        let subject = ascii(span(bytes, body + 0x44, 64)?)?;
        let name = format!("{issuer}-{subject}");
        let cert = Certificate {
            issuer,
            modulus: BigUint::from_bytes_be(span(bytes, body + 0x88, key_size)?),
            exponent: BigUint::from_bytes_be(span(bytes, body + 0x88 + key_size, 4)?),
            key_size,
            data: bytes.to_vec(),
            body,
        };
        ensure!(
            result.insert(name, cert).is_none(),
            "Duplicate certificate subject"
        );
        cursor += total;
        ensure!(result.len() <= 32, "Certificate chain too long");
    }
    Ok(result)
}
fn verify_signature(
    data: &[u8],
    body: usize,
    length: usize,
    issuer: &str,
    certs: &BTreeMap<String, Certificate>,
) -> Result<()> {
    ensure!(
        [0x10003, 0x10004].contains(&be32(data, 0)?),
        "Only SHA-256 RSA signatures are supported"
    );
    let cert = certs
        .get(issuer)
        .with_context(|| format!("Missing embedded signing certificate: {issuer}"))?;
    let signature_size = if be32(data, 0)? == 0x10003 { 512 } else { 256 };
    ensure!(
        cert.key_size == signature_size,
        "Certificate/signature size mismatch"
    );
    let signature = BigUint::from_bytes_be(span(data, 4, signature_size)?);
    ensure!(
        signature < cert.modulus
            && cert.modulus.bits() >= 1024
            && cert.exponent.bits() <= 32
            && cert.exponent > BigUint::from(1u8),
        "Invalid RSA public key or signature"
    );
    let decoded = signature
        .modpow(&cert.exponent, &cert.modulus)
        .to_bytes_be();
    ensure!(decoded.len() <= signature_size, "RSA signature overflow");
    let mut padded = vec![0; signature_size];
    padded[signature_size - decoded.len()..].copy_from_slice(&decoded);
    let digest = hash(span(data, body, length)?);
    let prefix = b"\x30\x31\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\x04\x20";
    let pad_end = signature_size - prefix.len() - 32 - 1;
    ensure!(
        padded[0] == 0
            && padded[1] == 1
            && padded[2..pad_end].iter().all(|b| *b == 255)
            && padded[pad_end] == 0
            && &padded[pad_end + 1..pad_end + 1 + prefix.len()] == prefix
            && padded[signature_size - 32..] == digest,
        "RSA SHA-256 signature mismatch for {issuer}"
    );
    Ok(())
}

#[derive(Default)]
struct Options {
    file: Option<PathBuf>,
    kind: Option<String>,
    verify: bool,
    strict_signatures: bool,
    quiet: bool,
    raw: bool,
    decompress: bool,
    list_exefs: bool,
    list_romfs: bool,
    index: u16,
    outputs: BTreeMap<String, PathBuf>,
}
fn resolve(cwd: &Path, value: &str) -> PathBuf {
    let p = Path::new(value);
    if p.is_absolute() {
        p.to_owned()
    } else {
        cwd.join(p)
    }
}
fn options(args: &[String], cwd: &Path) -> Result<Options> {
    let mut o = Options::default();
    let mut cursor = 0;
    while cursor < args.len() {
        let arg = &args[cursor];
        if let Some(flag) = arg.strip_prefix("--") {
            let (name, provided) = flag
                .split_once('=')
                .map_or((flag, None), |(k, v)| (k, Some(v)));
            match name {
                "verify" => o.verify = true,
                "strict-signatures" => {
                    o.verify = true;
                    o.strict_signatures = true;
                }
                "quiet" => o.quiet = true,
                "raw" => o.raw = true,
                "decompresscode" => o.decompress = true,
                "listexefs" => o.list_exefs = true,
                "listromfs" => o.list_romfs = true,
                "info" | "verbose" | "plain" => {}
                "intype" | "ncch" | "contents" | "content" | "certs" | "tik" | "tmd" | "footer"
                | "exheader" | "logo" | "plainrgn" | "exefs" | "romfs" | "exefsdir"
                | "romfsdir" => {
                    let value = if let Some(v) = provided {
                        v
                    } else {
                        cursor += 1;
                        args.get(cursor)
                            .with_context(|| format!("Missing --{name} parameter"))?
                    };
                    match name {
                        "intype" => o.kind = Some(value.to_ascii_lowercase()),
                        "ncch" => o.index = value.parse().context("Invalid content index")?,
                        _ => {
                            o.outputs.insert(
                                if name == "content" { "contents" } else { name }.into(),
                                resolve(cwd, value),
                            );
                        }
                    }
                }
                _ => bail!("Unsupported ctrtool option: --{name}"),
            }
            if provided.is_some()
                && [
                    "verify",
                    "strict-signatures",
                    "quiet",
                    "raw",
                    "decompresscode",
                    "listexefs",
                    "listromfs",
                    "info",
                    "verbose",
                    "plain",
                ]
                .contains(&name)
            {
                bail!("--{name} takes no value");
            }
        } else if let Some(flags) = arg.strip_prefix('-') {
            match arg.as_str() {
                "-t" | "-n" => {
                    cursor += 1;
                    let value = args.get(cursor).context("Missing option parameter")?;
                    if arg == "-t" {
                        o.kind = Some(value.to_ascii_lowercase())
                    } else {
                        o.index = value.parse()?
                    }
                }
                _ => {
                    for flag in flags.chars() {
                        match flag {
                            'y' => o.verify = true,
                            'q' => o.quiet = true,
                            'r' => o.raw = true,
                            'p' | 'i' | 'v' => {}
                            _ => bail!("Unsupported ctrtool flag -{flag}"),
                        }
                    }
                }
            }
        } else {
            ensure!(o.file.is_none(), "Only one input file may be specified");
            o.file = Some(resolve(cwd, arg));
        }
        cursor += 1;
    }
    ensure!(o.file.is_some(), "Missing input file");
    Ok(o)
}
fn safe_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0']),
        "Unsafe extraction filename"
    );
    Ok(())
}
fn write(path: &Path, bytes: &[u8], input: &Path) -> Result<()> {
    if path.exists() {
        ensure!(
            fs::canonicalize(path)? != fs::canonicalize(input)?,
            "Extraction cannot replace input"
        );
        ensure!(
            !fs::symlink_metadata(path)?.file_type().is_symlink(),
            "Refusing symlink output"
        );
    }
    let parent = path.parent().context("Missing output parent")?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
fn materialize(bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(bytes)?;
    Ok(file)
}
fn exefs_output(data: &[u8], o: &Options, input: &Path, text: &mut String) -> Result<()> {
    let entries = inspect_exefs(data, o.verify)?;
    for e in &entries {
        writeln!(
            text,
            "ExeFS section: {} offset=0x{:x} size=0x{:x}",
            e.name,
            e.offset - 0x200,
            e.size
        )?;
    }
    if let Some(dir) = o.outputs.get("exefsdir") {
        if dir.exists() {
            ensure!(
                !fs::symlink_metadata(dir)?.file_type().is_symlink() && dir.is_dir(),
                "Unsafe ExeFS extraction directory"
            );
        } else {
            fs::create_dir_all(dir)?;
        }
        let decompressed = if o.decompress {
            let temp = materialize(data)?;
            let scratch = tempfile::tempdir()?;
            nsui_3dstool::extract_exefs(temp.path(), Some(scratch.path()), None, true)?;
            Some(fs::read(scratch.path().join("code.bin"))?)
        } else {
            None
        };
        let mut destinations = BTreeSet::new();
        for e in entries {
            let name = format!("{}.bin", e.name.strip_prefix('.').unwrap_or(&e.name));
            safe_name(&name)?;
            ensure!(
                destinations.insert(name.clone()),
                "ExeFS output names collide after extension conversion"
            );
            let bytes = if e.name == ".code" {
                decompressed
                    .as_deref()
                    .unwrap_or(span(data, e.offset, e.size)?)
            } else {
                span(data, e.offset, e.size)?
            };
            write(&dir.join(name), bytes, input)?;
        }
    }
    Ok(())
}
fn romfs_output(data: &[u8], o: &Options, text: &mut String) -> Result<()> {
    nsui_3dstool::verify_romfs(data)?;
    writeln!(text, "RomFS: IVFC hash tree verified")?;
    if let Some(dir) = o.outputs.get("romfsdir") {
        let temp = materialize(data)?;
        nsui_3dstool::extract_romfs(temp.path(), dir)?;
    }
    if o.list_romfs {
        let temp = materialize(data)?;
        let dir = tempfile::tempdir()?;
        nsui_3dstool::extract_romfs(temp.path(), dir.path())?;
        list_files(dir.path(), dir.path(), 0, text)?;
    }
    Ok(())
}
fn list_files(dir: &Path, root: &Path, depth: usize, text: &mut String) -> Result<()> {
    ensure!(depth <= 128, "RomFS listing depth exceeded");
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if e.file_type()?.is_dir() {
            list_files(&e.path(), root, depth + 1, text)?;
        } else {
            writeln!(
                text,
                "RomFS file: {}",
                e.path().strip_prefix(root)?.display()
            )?;
        }
    }
    Ok(())
}
fn ncch_output(data: &[u8], o: &Options, input: &Path, text: &mut String) -> Result<()> {
    let info = inspect_ncch(data, o.verify)?;
    writeln!(
        text,
        "NCCH:\nTitle id: {:016x}\nProgram id: {:016x}\nProduct code: {}\nContent size: 0x{:x}",
        info.title_id, info.program_id, info.product_code, info.size
    )?;
    for (name, (offset, size)) in &info.sections {
        if let Some(path) = o.outputs.get(name) {
            write(path, span(data, *offset, *size)?, input)?;
        }
    }
    if let Some((offset, size)) = info.sections.get("exefs")
        && (o.verify || o.list_exefs || o.outputs.contains_key("exefsdir"))
    {
        exefs_output(span(data, *offset, *size)?, o, input, text)?;
    }
    if let Some((offset, size)) = info.sections.get("romfs")
        && (o.verify || o.list_romfs || o.outputs.contains_key("romfsdir"))
    {
        romfs_output(span(data, *offset, *size)?, o, text)?;
    }
    Ok(())
}

/// Inspect, extract and/or verify local unencrypted 3DS files. All output paths
/// resolve against `working_dir`; it never changes process-wide cwd.
pub fn run(args: &[String], working_dir: &Path) -> Result<String> {
    if args.is_empty()
        || args
            .iter()
            .any(|a| matches!(a.as_str(), "--help" | "-h" | "-help"))
    {
        return Ok(HELP.into());
    }
    if args == ["--version"] {
        return Ok("ctrtool-rs 0.1.0\n".into());
    }
    let o = options(args, working_dir)?;
    let input = o.file.as_ref().unwrap();
    let len = fs::metadata(input)?.len();
    ensure!(len <= LIMIT, "Input exceeds ctrtool's 2 GiB limit");
    let data = fs::read(input)?;
    let kind = if let Some(kind) = &o.kind {
        kind.as_str()
    } else if data.get(0x100..0x104) == Some(b"NCCH") {
        "ncch"
    } else if data.starts_with(b"IVFC") {
        "romfs"
    } else if data.get(..4) == Some(&0x2020u32.to_le_bytes()) {
        "cia"
    } else if signed_body(&data).is_ok() {
        if inspect_tmd(&data, false).is_ok() {
            "tmd"
        } else {
            "tik"
        }
    } else {
        bail!("Cannot identify format; use -t exefs or -t exheader for headerless structures");
    };
    let mut text = String::new();
    ensure!(
        !o.strict_signatures || kind == "cia",
        "--strict-signatures requires a CIA with an embedded certificate chain"
    );
    match kind {
        "cia" => {
            let info = inspect_cia(&data, o.verify)?;
            ensure!(
                !o.strict_signatures || info.signatures.iter().all(|s| s.valid),
                "CIA has invalid embedded-certificate signatures (common with CFW/test PKI)"
            );
            writeln!(
                text,
                "CiaHeader:\nTitleId: {:016x}\nTitleVersion: {}\nContentCount: {}",
                info.title_id,
                version(info.version),
                info.contents.len()
            )?;
            for (name, section) in [
                ("certs", info.certificates),
                ("tik", info.ticket),
                ("tmd", info.tmd),
                ("footer", info.footer),
            ] {
                if let Some(path) = o.outputs.get(name) {
                    write(path, span(&data, section.0, section.1)?, input)?;
                }
            }
            for content in &info.contents {
                writeln!(
                    text,
                    "Content: index=0x{:04x} id=0x{:08x} size=0x{:x}",
                    content.index, content.id, content.size
                )?;
                if let Some(prefix) = o.outputs.get("contents") {
                    let filename = prefix
                        .file_name()
                        .context("Invalid contents output prefix")?
                        .to_str()
                        .context("Content prefix is not UTF-8")?;
                    let path = prefix.with_file_name(format!(
                        "{filename}.{:04x}.{:08x}",
                        content.index, content.id
                    ));
                    write(&path, span(&data, content.offset, content.size)?, input)?;
                }
            }
            if !o.raw {
                let selected = info
                    .contents
                    .iter()
                    .find(|c| c.index == o.index)
                    .context("Selected CIA content is absent")?;
                let bytes = span(&data, selected.offset, selected.size)?;
                if bytes.get(0x100..0x104) == Some(b"NCCH") {
                    ncch_output(bytes, &o, input, &mut text)?;
                }
            }
            if o.verify {
                writeln!(text, "CIA content/TMD hashes: GOOD")?;
                for status in &info.signatures {
                    writeln!(
                        text,
                        "Signature {}: {} ({})",
                        status.section,
                        if status.valid { "GOOD" } else { "FAIL" },
                        status.detail
                    )?;
                }
                writeln!(
                    text,
                    "Certificate root trust and Nintendo NCCH signatures: NOT CHECKED"
                )?;
            }
        }
        "ncch" | "cxi" | "cfa" => ncch_output(&data, &o, input, &mut text)?,
        "exefs" => exefs_output(&data, &o, input, &mut text)?,
        "romfs" => romfs_output(&data, &o, &mut text)?,
        "exheader" | "exh" => {
            span(&data, 0, 0x400)?;
            writeln!(
                text,
                "ExHeader:\nName: {}\nProgram id: {:016x}\nJump id: {:016x}\nRemaster version: {}",
                ascii(span(&data, 0, 8)?)?,
                le64(&data, 0x200)?,
                le64(&data, 0x1c8)?,
                le16(&data, 0xe)?
            )?;
        }
        "tik" | "ticket" => {
            let info = inspect_ticket(&data)?;
            writeln!(
                text,
                "Ticket:\nIssuer: {}\nTitleId: {:016x}\nTicketVersion: {}\nTicketId: {:016x}\nDeviceId: {:08x}",
                info.issuer,
                info.title_id,
                version(info.version),
                info.ticket_id,
                info.device_id
            )?;
            if o.verify {
                writeln!(
                    text,
                    "Standalone ticket signature: NOT CHECKED (provide enclosing CIA certificate chain)"
                )?;
            }
        }
        "tmd" => {
            let info = inspect_tmd(&data, o.verify)?;
            writeln!(
                text,
                "TitleMetaData:\nIssuer: {}\nTitleId: {:016x}\nTitleVersion: {}\nContentCount: {}",
                info.issuer,
                info.title_id,
                version(info.version),
                info.records.len()
            )?;
            if o.verify {
                writeln!(
                    text,
                    "TMD content-info hashes: GOOD\nStandalone signature: NOT CHECKED (provide enclosing CIA certificate chain)"
                )?;
            }
        }
        other => bail!(
            "Unsupported ctrtool format {other}; encrypted/system-image workflows are not implemented"
        ),
    }
    Ok(if o.quiet { String::new() } else { text })
}
