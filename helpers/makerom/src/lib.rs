//! Rust translation of Project_CTR makerom's unencrypted NCCH-to-CIA path.
//!
//! The format builders follow `cia.c`, `tik.c`, `tmd.c`, and the MIT-licensed
//! test PKI in `pki/test.h`. This module has no FFI, native-code build step,
//! process spawning, or network access. Its signatures use the deliberately
//! public homebrew/test RSA key, so output requires custom firmware. As in
//! upstream makerom, that key does not match the public keys in the retained
//! certificate chain; content hashes do not establish Nintendo authenticity.

mod test_pki;

use anyhow::{Context, Result, bail, ensure};
use num_bigint::BigUint;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

const SIGNATURE_SIZE: usize = 0x140;
const TMD_HEADER_SIZE: usize = 0xc4;
const TMD_INFO_SIZE: usize = 64 * 0x24;
const TMD_CHUNK_SIZE: usize = 0x30;
const TICKET_HEADER_SIZE: usize = 0x164;
const CIA_HEADER_SIZE: usize = 0x2020;
const MAX_CIA_SIZE: usize = 2 * 1024 * 1024 * 1024;
const MAX_CONTENT_COUNT: usize = u16::MAX as usize;
const RSA2048_SHA256: u32 = 0x0001_0004;
const TICKET_ISSUER: &str = "Root-CA00000003-XS0000000c";
const TMD_ISSUER: &str = "Root-CA00000003-CP0000000b";

/// A decrypted NCCH image. The content index and ID must each be unique.
#[derive(Clone, Debug)]
pub struct Content {
    pub index: u16,
    pub id: u32,
    pub data: Vec<u8>,
    pub optional: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    /// Encoded title version: `(major << 10) | (minor << 4) | micro`.
    /// `None` uses the main application's exheader remaster version as major.
    pub version: Option<u16>,
    pub device_id: u32,
    pub eshop_account_id: u32,
    pub dlc: bool,
}

#[derive(Debug)]
struct NcchInfo {
    title_id: u64,
    program_id: u64,
    is_cfa: bool,
    remaster_version: u16,
    savedata_size: u32,
    exefs_offset: usize,
    exefs_size: usize,
}

/// Build a complete, unencrypted CIA using the public test certificate chain.
/// Input NCCH images are preserved byte-for-byte and all content hashes and
/// metadata tables are regenerated. Contents are emitted in ascending index order.
pub fn build_cia(contents: &[Content], options: &BuildOptions) -> Result<Vec<u8>> {
    ensure!(
        !contents.is_empty() && contents.len() <= MAX_CONTENT_COUNT,
        "A CIA needs 1–65535 content images"
    );
    let mut ordered = contents.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|content| content.index);
    ensure!(ordered[0].index == 0, "Content index 0 is required");
    let mut indices = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let main = inspect_ncch(&ordered[0].data).context("Validate content 0")?;
    ensure!(
        main.title_id == main.program_id,
        "Content 0's partition and program title IDs must match"
    );
    let mut content_size = 0usize;
    for content in &ordered {
        ensure!(
            indices.insert(content.index),
            "Duplicate content index {}",
            content.index
        );
        ensure!(
            ids.insert(content.id),
            "Duplicate content ID {:08x}",
            content.id
        );
        let info = inspect_ncch(&content.data)
            .with_context(|| format!("Validate content {}", content.index))?;
        ensure!(
            info.program_id == main.program_id,
            "Content {} has a different program ID",
            content.index
        );
        content_size = content_size
            .checked_add(content.data.len())
            .context("CIA content size overflow")?;
        ensure!(
            content_size <= MAX_CIA_SIZE,
            "CIA exceeds the 2 GiB implementation limit"
        );
    }
    let version = options
        .version
        .unwrap_or((main.remaster_version & 63) << 10);
    let metadata = metadata(&ordered[0].data, &main)?;
    let ticket = ticket(&ordered, options, main.title_id, version)?;
    let tmd = tmd(&ordered, options, &main, version)?;
    let certificate_size =
        test_pki::CA_CERT.len() + test_pki::TICKET_CERT.len() + test_pki::TMD_CERT.len();
    let certificate_offset = align(CIA_HEADER_SIZE, 64)?;
    let ticket_offset = align(certificate_offset + certificate_size, 64)?;
    let tmd_offset = align(ticket_offset + ticket.len(), 64)?;
    let content_offset = align(tmd_offset + tmd.len(), 64)?;
    let metadata_offset = align(
        content_offset
            .checked_add(content_size)
            .context("CIA size overflow")?,
        64,
    )?;
    let output_size = if metadata.is_empty() {
        content_offset + content_size
    } else {
        metadata_offset + metadata.len()
    };
    ensure!(
        output_size <= MAX_CIA_SIZE,
        "CIA exceeds the 2 GiB implementation limit"
    );
    let mut output = vec![0; output_size];
    put_le32(&mut output, 0, CIA_HEADER_SIZE as u32);
    put_le32(&mut output, 8, certificate_size as u32);
    put_le32(&mut output, 12, ticket.len() as u32);
    put_le32(&mut output, 16, tmd.len() as u32);
    put_le32(&mut output, 20, metadata.len() as u32);
    output[24..32].copy_from_slice(&(content_size as u64).to_le_bytes());
    for content in &ordered {
        output[0x20 + content.index as usize / 8] |= 0x80 >> (content.index % 8);
    }
    let mut offset = certificate_offset;
    for certificate in [
        &test_pki::CA_CERT[..],
        &test_pki::TICKET_CERT[..],
        &test_pki::TMD_CERT[..],
    ] {
        output[offset..offset + certificate.len()].copy_from_slice(certificate);
        offset += certificate.len();
    }
    output[ticket_offset..ticket_offset + ticket.len()].copy_from_slice(&ticket);
    output[tmd_offset..tmd_offset + tmd.len()].copy_from_slice(&tmd);
    offset = content_offset;
    for content in ordered {
        output[offset..offset + content.data.len()].copy_from_slice(&content.data);
        offset += content.data.len();
    }
    if !metadata.is_empty() {
        output[metadata_offset..].copy_from_slice(&metadata);
    }
    Ok(output)
}

fn inspect_ncch(data: &[u8]) -> Result<NcchInfo> {
    ensure!(
        data.len() >= 0x200 && data.get(0x100..0x104) == Some(b"NCCH"),
        "Expected an NCCH CXI/CFA image"
    );
    ensure!(
        data[0x18f] & 4 != 0,
        "Encrypted NCCH is unsupported; supply decrypted input"
    );
    let unit = 0x200usize
        .checked_shl(data[0x18e] as u32)
        .context("Invalid NCCH media-unit exponent")?;
    let declared = (le32(data, 0x104)? as usize)
        .checked_mul(unit)
        .context("NCCH size overflow")?;
    ensure!(
        declared == data.len(),
        "NCCH size field declares {declared} bytes but the input has {}",
        data.len()
    );
    let title_id = le64(data, 0x108)?;
    let program_id = le64(data, 0x118)?;
    ensure!(
        title_id != 0 && program_id != 0,
        "NCCH title IDs must be nonzero"
    );
    let is_cfa = data[0x18d] & 3 == 1;
    let exheader_size = le32(data, 0x180)? as usize;
    let mut remaster_version = 0;
    let mut savedata_size = 0;
    if !is_cfa {
        ensure!(
            exheader_size == 0x400,
            "Executable NCCH requires a 0x400-byte exheader"
        );
        let exheader = slice(data, 0x200, exheader_size)?;
        ensure!(
            Sha256::digest(exheader).as_slice() == &data[0x160..0x180],
            "NCCH exheader hash mismatch"
        );
        remaster_version = le16(exheader, 0xe)?;
        if (title_id >> 32) as u16 != 0x000e {
            savedata_size = le64(exheader, 0x1c0)? as u32;
        }
    }
    let (exefs_offset, exefs_size) = region(data, 0x1a0, 0x1a4, unit)?;
    for (name, offset_field, size_field, hash_size_field, hash_field) in [
        ("ExeFS", 0x1a0, 0x1a4, 0x1a8, 0x1c0),
        ("RomFS", 0x1b0, 0x1b4, 0x1b8, 0x1e0),
    ] {
        let (offset, size) = region(data, offset_field, size_field, unit)?;
        let hash_size = (le32(data, hash_size_field)? as usize)
            .checked_mul(unit)
            .context("NCCH hash size overflow")?;
        ensure!(
            hash_size <= size,
            "NCCH {name} hash region is larger than its filesystem"
        );
        if hash_size != 0 {
            ensure!(
                Sha256::digest(slice(data, offset, hash_size)?).as_slice()
                    == &data[hash_field..hash_field + 32],
                "NCCH {name} superblock hash mismatch"
            );
        }
    }
    Ok(NcchInfo {
        title_id,
        program_id,
        is_cfa,
        remaster_version,
        savedata_size,
        exefs_offset,
        exefs_size,
    })
}

fn metadata(data: &[u8], info: &NcchInfo) -> Result<Vec<u8>> {
    if info.is_cfa || info.exefs_size == 0 {
        return Ok(Vec::new());
    }
    let exefs = slice(data, info.exefs_offset, info.exefs_size)?;
    ensure!(exefs.len() >= 0x200, "Truncated ExeFS header");
    for entry in 0..10 {
        let offset = entry * 16;
        let name = &exefs[offset..offset + 8];
        if name.split(|b| *b == 0).next() != Some(b"icon".as_slice()) {
            continue;
        }
        let position = (le32(exefs, offset + 8)? as usize)
            .checked_add(0x200)
            .context("Icon offset overflow")?;
        let size = le32(exefs, offset + 12)? as usize;
        let icon = slice(exefs, position, size)?;
        ensure!(
            icon.len() == 0x36c0 && icon.starts_with(b"SMDH"),
            "NCCH icon is not a valid-size SMDH"
        );
        ensure!(
            Sha256::digest(icon).as_slice() == &exefs[0x1e0 - entry * 32..0x200 - entry * 32],
            "ExeFS icon hash mismatch"
        );
        let mut output = vec![0; 0x400 + icon.len()];
        output[..0x180].copy_from_slice(slice(data, 0x200 + 0x40, 0x180)?);
        output[0x300..0x304].copy_from_slice(slice(data, 0x200 + 0x208, 4)?);
        output[0x400..].copy_from_slice(icon);
        return Ok(output);
    }
    Ok(Vec::new())
}

fn ticket(
    contents: &[&Content],
    options: &BuildOptions,
    title_id: u64,
    version: u16,
) -> Result<Vec<u8>> {
    let groups = contents
        .iter()
        .map(|content| content.index / 0x400)
        .collect::<BTreeSet<_>>();
    let index_offset = SIGNATURE_SIZE + TICKET_HEADER_SIZE;
    let mut out = vec![0; index_offset + 0x28 + groups.len() * 0x84];
    let body = &mut out[SIGNATURE_SIZE..SIGNATURE_SIZE + TICKET_HEADER_SIZE];
    body[..TICKET_ISSUER.len()].copy_from_slice(TICKET_ISSUER.as_bytes());
    body[0x7c] = 1;
    let fingerprint = Sha256::digest(&contents[0].data);
    body[0x7f..0x8f].copy_from_slice(&fingerprint[..16]); // unused for plaintext contents
    let ticket_id = 0x0004_0000_0000_0000u64
        | (u64::from_be_bytes(fingerprint[..8].try_into()?) & 0x0000_ffff_ffff_ffff);
    body[0x90..0x98].copy_from_slice(&ticket_id.to_be_bytes());
    body[0x98..0x9c].copy_from_slice(&options.device_id.to_be_bytes());
    body[0x9c..0xa4].copy_from_slice(&title_id.to_be_bytes());
    body[0xa6..0xa8].copy_from_slice(&version.to_be_bytes());
    body[0xdc..0xe0].copy_from_slice(&options.eshop_account_id.to_be_bytes());
    let table = &mut out[index_offset..];
    for (offset, value) in [
        (0, 0x0001_0014),
        (4, table.len() as u32),
        (8, 0x14),
        (12, 0x0001_0014),
        (16, 0),
        (20, 0x28),
        (24, groups.len() as u32),
        (28, 0x84),
        (32, (groups.len() * 0x84) as u32),
        (36, 0x0003_0000),
    ] {
        put_be32(table, offset, value);
    }
    for (entry, group) in groups.iter().enumerate() {
        let start = 0x28 + entry * 0x84;
        put_be32(table, start, u32::from(*group) * 0x400);
        for content in contents
            .iter()
            .filter(|content| content.index / 0x400 == *group)
        {
            let index = content.index as usize & 0x3ff;
            table[start + 4 + index / 8] |= 1 << (index % 8);
        }
    }
    sign_section(&mut out, SIGNATURE_SIZE..)?;
    Ok(out)
}

fn tmd(
    contents: &[&Content],
    options: &BuildOptions,
    main: &NcchInfo,
    version: u16,
) -> Result<Vec<u8>> {
    let chunks_offset = SIGNATURE_SIZE + TMD_HEADER_SIZE + TMD_INFO_SIZE;
    let mut out = vec![0; chunks_offset + contents.len() * TMD_CHUNK_SIZE];
    for (entry, content) in contents.iter().enumerate() {
        let chunk = &mut out
            [chunks_offset + entry * TMD_CHUNK_SIZE..chunks_offset + (entry + 1) * TMD_CHUNK_SIZE];
        put_be32(chunk, 0, content.id);
        put_be16(chunk, 4, content.index);
        put_be16(
            chunk,
            6,
            if content.optional || (options.dlc && content.index != 0) {
                0x4000
            } else {
                0
            },
        );
        chunk[8..16].copy_from_slice(&(content.data.len() as u64).to_be_bytes());
        chunk[16..48].copy_from_slice(&Sha256::digest(&content.data));
    }
    let chunks_hash = Sha256::digest(&out[chunks_offset..]);
    let info_offset = SIGNATURE_SIZE + TMD_HEADER_SIZE;
    put_be16(&mut out, info_offset + 2, contents.len() as u16);
    out[info_offset + 4..info_offset + 36].copy_from_slice(&chunks_hash);
    let info_hash = Sha256::digest(&out[info_offset..chunks_offset]);
    let header = &mut out[SIGNATURE_SIZE..info_offset];
    header[..TMD_ISSUER.len()].copy_from_slice(TMD_ISSUER.as_bytes());
    header[0x40] = 1;
    header[0x4c..0x54].copy_from_slice(&main.title_id.to_be_bytes());
    put_be32(header, 0x54, 0x40);
    put_le32(header, 0x5a, main.savedata_size);
    put_be16(header, 0x9c, version);
    put_be16(header, 0x9e, contents.len() as u16);
    header[0xa4..0xc4].copy_from_slice(&info_hash);
    sign_section(&mut out, SIGNATURE_SIZE..info_offset)?;
    Ok(out)
}

fn sign_section(data: &mut [u8], signed: impl std::ops::RangeBounds<usize>) -> Result<()> {
    let start = match signed.start_bound() {
        std::ops::Bound::Included(&n) => n,
        std::ops::Bound::Excluded(&n) => n + 1,
        std::ops::Bound::Unbounded => 0,
    };
    let end = match signed.end_bound() {
        std::ops::Bound::Included(&n) => n + 1,
        std::ops::Bound::Excluded(&n) => n,
        std::ops::Bound::Unbounded => data.len(),
    };
    let hash = Sha256::digest(data.get(start..end).context("Invalid signature range")?);
    let signature = rsa_sign_hash(&hash)?;
    put_be32(data, 0, RSA2048_SHA256);
    data[4..260].copy_from_slice(&signature);
    Ok(())
}

/// PKCS#1 v1.5 SHA-256 using Project_CTR's intentionally public test key.
fn rsa_sign_hash(hash: &[u8]) -> Result<[u8; 256]> {
    const SHA256_DER: &[u8] = &[
        0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01,
        0x05, 0x00, 0x04, 0x20,
    ];
    ensure!(hash.len() == 32, "SHA-256 digest must have 32 bytes");
    let mut encoded = [0xff; 256];
    encoded[..2].copy_from_slice(&[0, 1]);
    let separator = 256 - 1 - SHA256_DER.len() - hash.len();
    encoded[separator] = 0;
    encoded[separator + 1..separator + 1 + SHA256_DER.len()].copy_from_slice(SHA256_DER);
    encoded[256 - hash.len()..].copy_from_slice(hash);
    let modulus = BigUint::from_bytes_be(&test_pki::TEST_MODULUS);
    let exponent = BigUint::from_bytes_be(&test_pki::TEST_PRIVATE_EXPONENT);
    let bytes = BigUint::from_bytes_be(&encoded)
        .modpow(&exponent, &modulus)
        .to_bytes_be();
    ensure!(bytes.len() <= 256, "Invalid test RSA signature size");
    let mut signature = [0; 256];
    signature[256 - bytes.len()..].copy_from_slice(&bytes);
    Ok(signature)
}

/// Run the supported makerom CLI without spawning any external program.
pub fn run(args: &[String], working_dir: &Path) -> Result<String> {
    if args.is_empty()
        || args
            .iter()
            .any(|arg| matches!(arg.as_str(), "-help" | "--help" | "-h" | "-exthelp"))
    {
        return Ok(help().into());
    }
    if args.len() == 1 && matches!(args[0].as_str(), "--version" | "-version") {
        return Ok("nsui-makerom 0.1.0 (Rust; unencrypted CIA assembly)\n".into());
    }
    let mut output = None;
    let mut format = "ncch";
    let mut options = BuildOptions::default();
    let mut specifications = Vec::new();
    let mut i = 0;
    let mut components = [None, None, None];
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-ignoresign" | "-v" => {}
            "-dlc" => options.dlc = true,
            "-f" => format = value(args, &mut i, arg)?,
            "-o" => output = Some(resolve(working_dir, value(args, &mut i, arg)?)),
            "-content" | "-i" => specifications.push(value(args, &mut i, arg)?.to_string()),
            "-ver" => {
                options.version = Some(
                    number(value(args, &mut i, arg)?)?
                        .try_into()
                        .context("Version must be 0–65535")?,
                )
            }
            "-major" | "-minor" | "-micro" => {
                let index = match arg {
                    "-major" => 0,
                    "-minor" => 1,
                    _ => 2,
                };
                let n = number(value(args, &mut i, arg)?)?;
                ensure!(
                    n <= if index == 2 { 15 } else { 63 },
                    "Invalid {arg} version component"
                );
                components[index] = Some(n as u16);
            }
            "-target" => {
                let target = value(args, &mut i, arg)?;
                ensure!(
                    target == "t",
                    "Only public homebrew/test signing (-target t) is supported"
                );
            }
            other => {
                bail!("Unsupported makerom option {other}; use --help for the implemented Rust CLI")
            }
        }
        i += 1;
    }
    ensure!(
        format == "cia",
        "This Rust makerom implements -f cia; ELF/RSF-to-NCCH and CCI creation are not implemented"
    );
    ensure!(
        !specifications.is_empty(),
        "Specify at least -content application.cxi:0:0"
    );
    ensure!(
        options.version.is_none() || components.iter().all(Option::is_none),
        "Use -ver or individual version components, not both"
    );
    let mut contents = Vec::new();
    for specification in specifications {
        let (path, index, id) = parse_content(&specification)?;
        let path = resolve(working_dir, &path);
        ensure!(
            fs::metadata(&path)
                .with_context(|| format!("Read {}", path.display()))?
                .len()
                <= MAX_CIA_SIZE as u64,
            "Input content exceeds 2 GiB"
        );
        let data = fs::read(&path).with_context(|| format!("Read {}", path.display()))?;
        contents.push(Content {
            index,
            id,
            data,
            optional: false,
        });
    }
    if components.iter().any(Option::is_some) {
        let main = contents
            .iter()
            .find(|content| content.index == 0)
            .context("Content index 0 is required")?;
        let major = components[0].unwrap_or(inspect_ncch(&main.data)?.remaster_version & 63);
        let minor = components[1].unwrap_or(0);
        let micro = components[2].unwrap_or(0);
        options.version = Some((major << 10) | (minor << 4) | micro);
    }
    let output = output.unwrap_or_else(|| working_dir.join("output.cia"));
    ensure!(output.file_name().is_some(), "Output must be a file path");
    for specification in args
        .windows(2)
        .filter(|pair| matches!(pair[0].as_str(), "-content" | "-i"))
    {
        let (input, _, _) = parse_content(&specification[1])?;
        if output.exists() {
            ensure!(
                fs::canonicalize(&output)? != fs::canonicalize(resolve(working_dir, &input))?,
                "Output cannot replace an input content file"
            );
        }
    }
    let data = build_cia(&contents, &options)?;
    fs::write(&output, &data).with_context(|| format!("Write {}", output.display()))?;
    Ok(format!(
        "Created {} ({} bytes; {} unencrypted contents; homebrew/test signatures)\n",
        output.display(),
        data.len(),
        contents.len()
    ))
}

fn parse_content(value: &str) -> Result<(String, u16, u32)> {
    let pieces = value.rsplitn(3, ':').collect::<Vec<_>>();
    ensure!(pieces.len() >= 2, "Content must be file:index[:id]");
    let (path, index, id) = if pieces.len() == 2 {
        (pieces[1], pieces[0], None)
    } else {
        (pieces[2], pieces[1], Some(pieces[0]))
    };
    ensure!(!path.is_empty(), "Content filename is empty");
    let index = u16::try_from(number(index)?).context("Content index must be 0–65535")?;
    let id = match id {
        Some(id) => u32::try_from(number(id)?).context("Content ID must fit in 32 bits")?,
        None => u32::from(index),
    };
    Ok((path.into(), index, id))
}
fn number(s: &str) -> Result<u64> {
    if let Some(s) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Ok(u64::from_str_radix(s, 16)?)
    } else {
        Ok(s.parse()?)
    }
}
fn value<'a>(args: &'a [String], i: &mut usize, name: &str) -> Result<&'a str> {
    *i += 1;
    args.get(*i)
        .map(String::as_str)
        .with_context(|| format!("Missing value after {name}"))
}
fn resolve(directory: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        directory.join(path)
    }
}
fn align(value: usize, alignment: usize) -> Result<usize> {
    value
        .checked_add(alignment - 1)
        .map(|n| n & !(alignment - 1))
        .context("Alignment overflow")
}
fn region(data: &[u8], offset: usize, size: usize, unit: usize) -> Result<(usize, usize)> {
    let offset = (le32(data, offset)? as usize)
        .checked_mul(unit)
        .context("NCCH region offset overflow")?;
    let size = (le32(data, size)? as usize)
        .checked_mul(unit)
        .context("NCCH region size overflow")?;
    if size != 0 {
        ensure!(offset >= 0x200, "NCCH region overlaps the header");
        slice(data, offset, size)?;
    }
    Ok((offset, size))
}
fn slice(data: &[u8], offset: usize, size: usize) -> Result<&[u8]> {
    let end = offset
        .checked_add(size)
        .context("Container offset overflow")?;
    data.get(offset..end).context("Truncated NCCH data")
}
fn le16(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(slice(data, offset, 2)?.try_into()?))
}
fn le32(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(slice(data, offset, 4)?.try_into()?))
}
fn le64(data: &[u8], offset: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(slice(data, offset, 8)?.try_into()?))
}
fn put_le32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
fn put_be16(data: &mut [u8], offset: usize, value: u16) {
    data[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}
fn put_be32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}
fn help() -> &'static str {
    "nsui-makerom — Rust homebrew/CFW CIA assembler\n\nmakerom -f cia -ignoresign -ver <0..65535> -content <file>:<index>[:<id>] [-content ...] -o <file>\n\nSupports plaintext NCCH CXI/CFA inputs, test PKI signatures, metadata, sparse content indices, -major/-minor/-micro, -dlc, -target t.\nUnsupported: encrypted contents, Nintendo production signing, ELF/RSF compilation, CCI/SRL input or output, external keys.\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        let mut data = vec![0; 0x4400];
        data[0x100..0x104].copy_from_slice(b"NCCH");
        put_le32(&mut data, 0x104, 0x22);
        let id = 0x0004_0000_0ff3_ff00u64;
        for offset in [0x108, 0x118] {
            data[offset..offset + 8].copy_from_slice(&id.to_le_bytes());
        }
        data[0x150..0x15b].copy_from_slice(b"CTR-P-TEST\0");
        put_le32(&mut data, 0x180, 0x400);
        data[0x18c] = 1;
        data[0x18d] = 3;
        data[0x18f] = 4;
        data[0x20e..0x210].copy_from_slice(&3u16.to_le_bytes());
        data[0x3c0..0x3c8].copy_from_slice(&0x10000u64.to_le_bytes());
        data[0x408..0x40c].copy_from_slice(&0x202u32.to_le_bytes());
        for index in 0..0x180 {
            data[0x240 + index] = (index % 251) as u8;
        }
        let hash = Sha256::digest(&data[0x200..0x600]);
        data[0x160..0x180].copy_from_slice(&hash);
        put_le32(&mut data, 0x1a0, 5);
        put_le32(&mut data, 0x1a4, 0x1d);
        put_le32(&mut data, 0x1a8, 1);
        data[0xa00..0xa04].copy_from_slice(b"icon");
        put_le32(&mut data, 0xa0c, 0x36c0);
        data[0xc00..0xc04].copy_from_slice(b"SMDH");
        let hash = Sha256::digest(&data[0xc00..0x42c0]);
        data[0xbe0..0xc00].copy_from_slice(&hash);
        let hash = Sha256::digest(&data[0xa00..0xc00]);
        data[0x1c0..0x1e0].copy_from_slice(&hash);
        data
    }
    fn sections(cia: &[u8]) -> (usize, usize, usize, usize) {
        let certificate = align(le32(cia, 0).unwrap() as usize, 64).unwrap();
        let ticket = align(certificate + le32(cia, 8).unwrap() as usize, 64).unwrap();
        let tmd = align(ticket + le32(cia, 12).unwrap() as usize, 64).unwrap();
        let content = align(tmd + le32(cia, 16).unwrap() as usize, 64).unwrap();
        let meta = align(content + le64(cia, 24).unwrap() as usize, 64).unwrap();
        (ticket, tmd, content, meta)
    }
    fn verify_signature(signed: &[u8], signature: &[u8]) {
        let encoded = BigUint::from_bytes_be(signature)
            .modpow(
                &BigUint::from(65537u32),
                &BigUint::from_bytes_be(&test_pki::TEST_MODULUS),
            )
            .to_bytes_be();
        assert_eq!(encoded.len(), 255);
        assert_eq!(encoded[0], 1);
        assert_eq!(
            &encoded[encoded.len() - 32..],
            Sha256::digest(signed).as_slice()
        );
    }
    fn certificate_key(certificate: &[u8]) -> (BigUint, BigUint) {
        let signature_type = u32::from_be_bytes(certificate[..4].try_into().unwrap());
        let header = match signature_type {
            0x10003 => 0x240,
            0x10004 => 0x140,
            _ => panic!("Expected an RSA SHA-256 certificate"),
        };
        assert_eq!(
            u32::from_be_bytes(
                certificate[header + 0x40..header + 0x44]
                    .try_into()
                    .unwrap()
            ),
            1,
            "Expected a 2048-bit certificate public key"
        );
        let key = header + 0x88;
        (
            BigUint::from_bytes_be(&certificate[key..key + 0x100]),
            BigUint::from_bytes_be(&certificate[key + 0x100..key + 0x104]),
        )
    }
    #[test]
    fn fallback_test_signatures_do_not_claim_certificate_authenticity() {
        // This mismatch is present in upstream pki/test.h, and changing either
        // key would break exact parity with its CFW-oriented makerom output.
        let cia = build_cia(
            &[Content {
                index: 0,
                id: 0,
                data: fixture(),
                optional: false,
            }],
            &BuildOptions::default(),
        )
        .unwrap();
        let (ticket, tmd, _, _) = sections(&cia);
        let test_modulus = BigUint::from_bytes_be(&test_pki::TEST_MODULUS);
        for (certificate, offset, end) in [
            (
                &test_pki::TICKET_CERT[..],
                ticket,
                ticket + le32(&cia, 12).unwrap() as usize,
            ),
            (
                &test_pki::TMD_CERT[..],
                tmd,
                tmd + SIGNATURE_SIZE + TMD_HEADER_SIZE,
            ),
        ] {
            let (certificate_modulus, exponent) = certificate_key(certificate);
            assert_eq!(exponent, BigUint::from(65537u32));
            assert_ne!(certificate_modulus, test_modulus);
            let signature = &cia[offset + 4..offset + 0x104];
            let payload = &cia[offset + SIGNATURE_SIZE..end];
            verify_signature(payload, signature);
            let recovered = BigUint::from_bytes_be(signature)
                .modpow(&exponent, &certificate_modulus)
                .to_bytes_be();
            let actual_hash = Sha256::digest(payload);
            assert!(
                recovered.len() < 32
                    || &recovered[recovered.len() - 32..] != actual_hash.as_slice(),
                "Fallback signatures must not pass embedded-certificate authentication"
            );
        }
    }
    #[test]
    fn assembles_hashes_signatures_rights_and_metadata() {
        let input = fixture();
        let cia = build_cia(
            &[Content {
                index: 0,
                id: 0,
                data: input.clone(),
                optional: false,
            }],
            &BuildOptions {
                version: Some(0x834),
                ..Default::default()
            },
        )
        .unwrap();
        let (ticket, tmd, content, meta) = sections(&cia);
        assert_eq!(&cia[content..content + input.len()], &input);
        assert_eq!(
            &cia[ticket + 0x1dc..ticket + 0x1e4],
            &0x0004_0000_0ff3_ff00u64.to_be_bytes()
        );
        assert_eq!(
            &cia[ticket + 0x1e6..ticket + 0x1e8],
            &0x834u16.to_be_bytes()
        );
        assert_eq!(&cia[tmd + 0x1dc..tmd + 0x1de], &0x834u16.to_be_bytes());
        assert_eq!(&cia[tmd + 0x19a..tmd + 0x19e], &0x10000u32.to_le_bytes());
        assert_eq!(
            &cia[tmd + 0xb04 + 16..tmd + 0xb34],
            Sha256::digest(&input).as_slice()
        );
        assert_eq!(
            &cia[tmd + 0x208..tmd + 0x228],
            Sha256::digest(&cia[tmd + 0xb04..tmd + 0xb34]).as_slice()
        );
        assert_eq!(
            &cia[tmd + 0x1e4..tmd + 0x204],
            Sha256::digest(&cia[tmd + 0x204..tmd + 0xb04]).as_slice()
        );
        verify_signature(&cia[tmd + 0x140..tmd + 0x204], &cia[tmd + 4..tmd + 0x104]);
        verify_signature(
            &cia[ticket + 0x140..ticket + le32(&cia, 12).unwrap() as usize],
            &cia[ticket + 4..ticket + 0x104],
        );
        assert_eq!(cia[0x20], 0x80);
        assert_eq!(cia[ticket + 0x2d0], 1);
        assert_eq!(le32(&cia, 20).unwrap(), 0x3ac0);
        assert_eq!(&cia[meta..meta + 0x180], &input[0x240..0x3c0]);
        assert_eq!(&cia[meta + 0x300..meta + 0x304], &input[0x408..0x40c]);
        assert_eq!(&cia[meta + 0x400..meta + 0x3ac0], &input[0xc00..0x42c0]);
    }
    #[test]
    fn supports_sparse_indices_and_dlc_rights() {
        let image = fixture();
        let cia = build_cia(
            &[
                Content {
                    index: 1024,
                    id: 5,
                    data: image.clone(),
                    optional: false,
                },
                Content {
                    index: 0,
                    id: 1,
                    data: image,
                    optional: false,
                },
            ],
            &BuildOptions {
                dlc: true,
                ..Default::default()
            },
        )
        .unwrap();
        let (ticket, tmd, _, _) = sections(&cia);
        assert_eq!(cia[0x20], 0x80);
        assert_eq!(cia[0x20 + 128], 0x80);
        assert_eq!(&cia[tmd + 0x1dc..tmd + 0x1de], &0xc00u16.to_be_bytes());
        assert_eq!(
            &cia[tmd + 0xb04 + 0x30 + 4..tmd + 0xb04 + 0x30 + 8],
            &[4, 0, 0x40, 0]
        );
        assert_eq!(
            &cia[ticket + 0x2a4 + 24..ticket + 0x2a4 + 28],
            &2u32.to_be_bytes()
        );
        assert_eq!(
            &cia[ticket + 0x2cc + 0x84..ticket + 0x2cc + 0x84 + 4],
            &1024u32.to_be_bytes()
        );
        assert_eq!(cia[ticket + 0x2cc + 0x84 + 4], 1);
    }
    #[test]
    fn rejects_malformed_or_encrypted_inputs() {
        for size in [0, 1, 0x1ff, 0x200, 0x400] {
            assert!(
                build_cia(
                    &[Content {
                        index: 0,
                        id: 0,
                        data: vec![0xff; size],
                        optional: false
                    }],
                    &BuildOptions::default()
                )
                .is_err()
            );
        }
        let mut encrypted = fixture();
        encrypted[0x18f] = 0;
        assert!(
            build_cia(
                &[Content {
                    index: 0,
                    id: 0,
                    data: encrypted,
                    optional: false
                }],
                &BuildOptions::default()
            )
            .is_err()
        );
        let mut corrupted = fixture();
        corrupted[0x300] ^= 1;
        assert!(
            build_cia(
                &[Content {
                    index: 0,
                    id: 0,
                    data: corrupted,
                    optional: false
                }],
                &BuildOptions::default()
            )
            .is_err()
        );
        let image = fixture();
        assert!(
            build_cia(
                &[
                    Content {
                        index: 0,
                        id: 0,
                        data: image.clone(),
                        optional: false
                    },
                    Content {
                        index: 1,
                        id: 0,
                        data: image.clone(),
                        optional: false
                    }
                ],
                &BuildOptions::default()
            )
            .is_err()
        );
        assert!(
            build_cia(
                &[Content {
                    index: 1,
                    id: 1,
                    data: image,
                    optional: false
                }],
                &BuildOptions::default()
            )
            .is_err()
        );
    }
    #[test]
    fn cli_handles_help_versions_and_relative_paths() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("game.cxi"), fixture()).unwrap();
        let args = [
            "-f",
            "cia",
            "-ignoresign",
            "-ver",
            "2100",
            "-content",
            "game.cxi:0:0x10",
            "-o",
            "game.cia",
        ]
        .map(str::to_string);
        assert!(run(&args, temp.path()).unwrap().contains("Created"));
        let cia = fs::read(temp.path().join("game.cia")).unwrap();
        let (_, tmd, _, _) = sections(&cia);
        assert_eq!(&cia[tmd + 0x1dc..tmd + 0x1de], &0x834u16.to_be_bytes());
        assert_eq!(&cia[tmd + 0xb04..tmd + 0xb08], &16u32.to_be_bytes());
        assert!(
            run(&["--help".into()], temp.path())
                .unwrap()
                .contains("Rust")
        );
        assert!(run(&["-f".into()], temp.path()).is_err());
        assert!(run(&["-f".into(), "ncch".into()], temp.path()).is_err());
    }
    #[test]
    #[ignore = "Optional differential check requires the original native makerom and ctrtool executables"]
    fn matches_upstream_test_signed_tmd_and_metadata() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let temp = tempfile::tempdir().unwrap();
        let image = fixture();
        fs::write(temp.path().join("game.cxi"), &image).unwrap();
        let rust = build_cia(
            &[Content {
                index: 0,
                id: 0,
                data: image,
                optional: false,
            }],
            &BuildOptions {
                version: Some(0x834),
                ..Default::default()
            },
        )
        .unwrap();
        fs::write(temp.path().join("rust.cia"), &rust).unwrap();
        let result = std::process::Command::new(root.join("tools/native/makerom"))
            .args([
                "-f",
                "cia",
                "-ignoresign",
                "-target",
                "t",
                "-ver",
                "2100",
                "-content",
                "game.cxi:0:0",
                "-o",
                "native.cia",
            ])
            .current_dir(temp.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let native = fs::read(temp.path().join("native.cia")).unwrap();
        let (_, rtmd, _, rmeta) = sections(&rust);
        let (_, ntmd, _, nmeta) = sections(&native);
        assert_eq!(
            &rust[rtmd..rtmd + le32(&rust, 16).unwrap() as usize],
            &native[ntmd..ntmd + le32(&native, 16).unwrap() as usize],
            "Complete deterministic signed TMD differs"
        );
        assert_eq!(&rust[rmeta..], &native[nmeta..], "Metadata differs");
        let result = std::process::Command::new(root.join("tools/native/ctrtool"))
            .arg("rust.cia")
            .current_dir(temp.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let output = String::from_utf8_lossy(&result.stdout);
        assert!(output.contains("2.3.4"));
    }
}
