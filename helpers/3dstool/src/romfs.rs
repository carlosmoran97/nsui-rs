use crate::util::*;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

const NONE: usize = u32::MAX as usize;
const BLOCK: usize = 0x1000;
const MAX_ENTRIES: usize = 1_000_000;
const MAX_DEPTH: usize = 128;

struct Tree {
    name: String,
    dirs: Vec<Tree>,
    files: Vec<(String, PathBuf)>,
}
struct Dir {
    name: String,
    parent: usize,
    sibling: usize,
    child: usize,
    file: usize,
    previous: usize,
    offset: usize,
}
struct File {
    name: String,
    path: PathBuf,
    parent: usize,
    sibling: usize,
    previous: usize,
    offset: usize,
    data: usize,
    size: usize,
}
fn name_bytes(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}
fn buckets(entries: usize) -> usize {
    if entries < 3 {
        3
    } else if entries <= 19 {
        entries | 1
    } else {
        let mut n = entries;
        while [2, 3, 5, 7, 11, 13, 17]
            .iter()
            .any(|p| n.is_multiple_of(*p))
        {
            n += 1;
        }
        n
    }
}
fn bucket(parent: usize, name: &str, count: usize) -> usize {
    let mut n = (parent as u32) ^ 123456789;
    for c in name.encode_utf16() {
        n = n.rotate_right(5) ^ c as u32;
    }
    n as usize % count
}
fn scan(path: &Path, name: String, depth: usize, count: &mut usize) -> Result<Tree> {
    ensure!(
        depth <= MAX_DEPTH,
        "RomFS directory nesting exceeds {MAX_DEPTH}"
    );
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir() && !meta.file_type().is_symlink(),
        "RomFS source must be a regular directory"
    );
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        ensure!(
            !kind.is_symlink(),
            "RomFS source cannot contain symlinks: {}",
            entry.path().display()
        );
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("RomFS filenames must be UTF-8"))?
            .nfc()
            .collect::<String>();
        safe_name(&name)?;
        let key = name.to_ascii_uppercase();
        ensure!(
            seen.insert(key.clone()),
            "RomFS filenames collide after normalization/case folding: {name}"
        );
        *count += 1;
        ensure!(*count <= MAX_ENTRIES, "Too many RomFS entries");
        if kind.is_dir() {
            let tree = scan(&entry.path(), name, depth + 1, count)?;
            if !tree.dirs.is_empty() || !tree.files.is_empty() {
                dirs.push((key, tree));
            }
        } else {
            ensure!(
                kind.is_file(),
                "RomFS inputs must be regular files or directories"
            );
            files.push((key, name, entry.path()));
        }
    }
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Tree {
        name,
        dirs: dirs.into_iter().map(|p| p.1).collect(),
        files: files.into_iter().map(|(_, n, p)| (n, p)).collect(),
    })
}
fn collect(tree: &Tree, index: usize, dirs: &mut Vec<Dir>, files: &mut Vec<File>) -> Result<()> {
    let first = dirs.len();
    for (i, child) in tree.dirs.iter().enumerate() {
        dirs.push(Dir {
            name: child.name.clone(),
            parent: index,
            sibling: if i + 1 < tree.dirs.len() {
                first + i + 1
            } else {
                NONE
            },
            child: NONE,
            file: NONE,
            previous: NONE,
            offset: 0,
        });
    }
    if !tree.dirs.is_empty() {
        dirs[index].child = first;
    }
    let first_file = files.len();
    for (i, (name, path)) in tree.files.iter().enumerate() {
        let size: usize = fs::metadata(path)?.len().try_into()?;
        ensure!(size <= MAX_FILE, "RomFS input exceeds 1 GiB");
        files.push(File {
            name: name.clone(),
            path: path.clone(),
            parent: index,
            sibling: if i + 1 < tree.files.len() {
                first_file + i + 1
            } else {
                NONE
            },
            previous: NONE,
            offset: 0,
            data: 0,
            size,
        });
    }
    if !tree.files.is_empty() {
        dirs[index].file = first_file;
    }
    for (i, child) in tree.dirs.iter().enumerate() {
        collect(child, first + i, dirs, files)?;
    }
    Ok(())
}
fn hash_blocks(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for block in bytes.chunks(BLOCK) {
        if block.len() == BLOCK {
            out.extend_from_slice(&hash(block));
        } else {
            let mut b = [0u8; BLOCK];
            b[..block.len()].copy_from_slice(block);
            out.extend_from_slice(&hash(&b));
        }
    }
    out
}

/// Build an IVFC RomFS with UTF-16LE entry tables and a complete SHA-256 hierarchy.
pub fn create_romfs(file: &Path, dir: &Path) -> Result<()> {
    let tree = scan(dir, String::new(), 0, &mut 0)?;
    let mut dirs = vec![Dir {
        name: String::new(),
        parent: 0,
        sibling: NONE,
        child: NONE,
        file: NONE,
        previous: NONE,
        offset: 0,
    }];
    let mut files = Vec::new();
    collect(&tree, 0, &mut dirs, &mut files)?;
    let mut dir_size = 0;
    for d in &mut dirs {
        d.offset = dir_size;
        dir_size = dir_size
            .checked_add(24 + align(name_bytes(&d.name).len(), 4)?)
            .context("RomFS directory table overflow")?;
    }
    let mut file_size = 0;
    let mut data_size = 0;
    for f in &mut files {
        f.offset = file_size;
        file_size = file_size
            .checked_add(32 + align(name_bytes(&f.name).len(), 4)?)
            .context("RomFS file table overflow")?;
        f.data = align(data_size, 16)?;
        data_size = f.data.checked_add(f.size).context("RomFS size overflow")?;
    }
    let mut dir_buckets = vec![NONE; buckets(dirs.len())];
    let mut file_buckets = vec![NONE; buckets(files.len())];
    for i in 0..dirs.len() {
        let key = bucket(
            dirs[dirs[i].parent].offset,
            &dirs[i].name,
            dir_buckets.len(),
        );
        dirs[i].previous = dir_buckets[key];
        dir_buckets[key] = i;
    }
    for (i, f) in files.iter_mut().enumerate() {
        let key = bucket(dirs[f.parent].offset, &f.name, file_buckets.len());
        f.previous = file_buckets[key];
        file_buckets[key] = i;
    }
    let dir_hash_off = 40;
    let dir_off = dir_hash_off + dir_buckets.len() * 4;
    let file_hash_off = dir_off + dir_size;
    let file_off = file_hash_off + file_buckets.len() * 4;
    let data_off = align(file_off + file_size, 16)?;
    let level3_size = data_off
        .checked_add(data_size)
        .context("RomFS size overflow")?;
    ensure!(level3_size <= MAX_FILE, "RomFS exceeds 1 GiB helper limit");
    let mut l3 = vec![0; level3_size];
    set32(&mut l3, 0, 40)?;
    for (i, (off, len)) in [
        (dir_hash_off, dir_buckets.len() * 4),
        (dir_off, dir_size),
        (file_hash_off, file_buckets.len() * 4),
        (file_off, file_size),
    ]
    .into_iter()
    .enumerate()
    {
        set32(&mut l3, 4 + i * 8, off)?;
        set32(&mut l3, 8 + i * 8, len)?;
    }
    set32(&mut l3, 36, data_off)?;
    let dir_ptr = |i: usize| if i == NONE { NONE } else { dirs[i].offset };
    let file_ptr = |i: usize| if i == NONE { NONE } else { files[i].offset };
    for (i, value) in dir_buckets.iter().enumerate() {
        set32(&mut l3, dir_hash_off + i * 4, dir_ptr(*value))?;
    }
    for (i, value) in file_buckets.iter().enumerate() {
        set32(&mut l3, file_hash_off + i * 4, file_ptr(*value))?;
    }
    for d in &dirs {
        let start = dir_off + d.offset;
        let name = name_bytes(&d.name);
        for (i, v) in [
            dir_ptr(d.parent),
            dir_ptr(d.sibling),
            dir_ptr(d.child),
            file_ptr(d.file),
            dir_ptr(d.previous),
            name.len(),
        ]
        .into_iter()
        .enumerate()
        {
            set32(&mut l3, start + i * 4, v)?;
        }
        l3[start + 24..start + 24 + name.len()].copy_from_slice(&name);
    }
    for f in &files {
        let start = file_off + f.offset;
        let name = name_bytes(&f.name);
        set32(&mut l3, start, dir_ptr(f.parent))?;
        set32(&mut l3, start + 4, file_ptr(f.sibling))?;
        set64(&mut l3, start + 8, f.data)?;
        set64(&mut l3, start + 16, f.size)?;
        set32(&mut l3, start + 24, file_ptr(f.previous))?;
        set32(&mut l3, start + 28, name.len())?;
        l3[start + 32..start + 32 + name.len()].copy_from_slice(&name);
        let data = read(&f.path)?;
        ensure!(
            data.len() == f.size,
            "RomFS source changed during build: {}",
            f.path.display()
        );
        l3[data_off + f.data..data_off + f.data + f.size].copy_from_slice(&data);
    }
    let l2 = hash_blocks(&l3);
    let l1 = hash_blocks(&l2);
    let l0 = hash_blocks(&l1);
    let physical3 = align(0x60 + l0.len(), BLOCK)?;
    let physical1 = physical3 + align(l3.len(), BLOCK)?;
    let physical2 = physical1 + align(l1.len(), BLOCK)?;
    let total = physical2 + align(l2.len(), BLOCK)?;
    let mut out = Vec::new();
    resize(&mut out, total)?;
    out[..4].copy_from_slice(b"IVFC");
    set32(&mut out, 4, 0x10000)?;
    set32(&mut out, 8, l0.len())?;
    let logical2 = align(l1.len(), BLOCK)?;
    let logical3 = align(logical2 + l2.len(), BLOCK)?;
    for (i, (logical, size)) in [(0, l1.len()), (logical2, l2.len()), (logical3, l3.len())]
        .into_iter()
        .enumerate()
    {
        set64(&mut out, 12 + i * 24, logical)?;
        set64(&mut out, 20 + i * 24, size)?;
        set32(&mut out, 28 + i * 24, 12)?;
    }
    set32(&mut out, 0x54, 0x5c)?;
    out[0x60..0x60 + l0.len()].copy_from_slice(&l0);
    out[physical3..physical3 + l3.len()].copy_from_slice(&l3);
    out[physical1..physical1 + l1.len()].copy_from_slice(&l1);
    out[physical2..physical2 + l2.len()].copy_from_slice(&l2);
    fs::write(file, out)?;
    Ok(())
}

struct Layout {
    physical3: usize,
    physical1: usize,
    physical2: usize,
    l0: usize,
    l1: usize,
    l2: usize,
    l3: usize,
}
fn layout(data: &[u8]) -> Result<Layout> {
    ensure!(
        range(data, 0, 0x5c)?.get(..4) == Some(b"IVFC"),
        "Not an IVFC RomFS"
    );
    ensure!(u32le(data, 4)? == 0x10000, "Unsupported IVFC version");
    for off in [28, 52, 76] {
        ensure!(
            u32le(data, off)? == 12,
            "Only 4096-byte IVFC blocks are supported"
        );
    }
    let l0 = u32le(data, 8)? as usize;
    let l1: usize = u64le(data, 20)?.try_into()?;
    let l2: usize = u64le(data, 44)?.try_into()?;
    let l3: usize = u64le(data, 68)?.try_into()?;
    ensure!(
        l0 > 0
            && l0.is_multiple_of(32)
            && l1 > 0
            && l1.is_multiple_of(32)
            && l2 > 0
            && l2.is_multiple_of(32)
            && l3 >= 40,
        "Invalid IVFC level sizes"
    );
    ensure!(
        l2 == align(l3, BLOCK)? / BLOCK * 32
            && l1 == align(l2, BLOCK)? / BLOCK * 32
            && l0 == align(l1, BLOCK)? / BLOCK * 32,
        "Inconsistent IVFC hash table sizes"
    );
    let header_size = u32le(data, 0x54)? as usize;
    ensure!(
        (0x5c..=0x1000).contains(&header_size),
        "Invalid IVFC header size"
    );
    let physical3 = align(
        align(header_size, 32)?
            .checked_add(l0)
            .context("IVFC offset overflow")?,
        BLOCK,
    )?;
    let physical1 = physical3
        .checked_add(align(l3, BLOCK)?)
        .context("IVFC offset overflow")?;
    let physical2 = physical1
        .checked_add(align(l1, BLOCK)?)
        .context("IVFC offset overflow")?;
    range(data, align(header_size, 32)?, l0)?;
    range(data, physical3, align(l3, BLOCK)?)?;
    range(data, physical1, align(l1, BLOCK)?)?;
    range(data, physical2, align(l2, BLOCK)?)?;
    Ok(Layout {
        physical3,
        physical1,
        physical2,
        l0,
        l1,
        l2,
        l3,
    })
}
/// Verify all three IVFC levels, not only the NCCH's master-hash region.
pub fn verify_romfs(data: &[u8]) -> Result<()> {
    let l = layout(data)?;
    for (name, offset, size, hash_offset, hash_size) in [
        ("level 3", l.physical3, l.l3, l.physical2, l.l2),
        ("level 2", l.physical2, l.l2, l.physical1, l.l1),
        (
            "level 1",
            l.physical1,
            l.l1,
            align(u32le(data, 0x54)? as usize, 32)?,
            l.l0,
        ),
    ] {
        let expected = range(data, hash_offset, hash_size)?;
        let actual = hash_blocks(range(data, offset, size)?);
        ensure!(actual == expected, "IVFC {name} hash mismatch");
    }
    Ok(())
}

/// Extract validated entry tables without following symbolic links or traversal names.
pub fn extract_romfs(file: &Path, dir: &Path) -> Result<()> {
    let data = read(file)?;
    verify_romfs(&data)?;
    let l = layout(&data)?;
    let level = range(&data, l.physical3, l.l3)?;
    ensure!(u32le(level, 0)? == 40, "Invalid RomFS metadata header");
    let mut sections = Vec::new();
    for i in 0..4 {
        let off = u32le(level, 4 + i * 8)? as usize;
        let len = u32le(level, 8 + i * 8)? as usize;
        ensure!(off >= 40, "RomFS section overlaps metadata header");
        range(level, off, len)?;
        sections.push((off, len));
    }
    let data_offset = u32le(level, 36)? as usize;
    ensure!(
        data_offset <= level.len() && data_offset >= sections[3].0 + sections[3].1,
        "Invalid RomFS data offset"
    );
    for pair in sections.windows(2) {
        ensure!(
            pair[0].0 + pair[0].1 <= pair[1].0,
            "Overlapping RomFS metadata sections"
        );
    }
    let dirs = range(level, sections[1].0, sections[1].1)?;
    let files = range(level, sections[3].0, sections[3].1)?;
    ensure_dir(dir)?;
    let mut state = Extraction {
        dirs,
        files,
        data: level,
        data_offset,
        seen_dirs: HashSet::new(),
        seen_files: HashSet::new(),
        destinations: HashSet::new(),
    };
    state.directory(0, dir, 0, true)?;
    Ok(())
}
struct Extraction<'a> {
    dirs: &'a [u8],
    files: &'a [u8],
    data: &'a [u8],
    data_offset: usize,
    seen_dirs: HashSet<usize>,
    seen_files: HashSet<usize>,
    destinations: HashSet<String>,
}
impl Extraction<'_> {
    fn directory(&mut self, off: usize, parent: &Path, depth: usize, root: bool) -> Result<()> {
        ensure!(
            depth <= MAX_DEPTH && self.seen_dirs.len() + self.seen_files.len() < MAX_ENTRIES,
            "RomFS extraction traversal limit exceeded"
        );
        ensure!(
            off.is_multiple_of(4) && self.seen_dirs.insert(off),
            "Cyclic or unaligned RomFS directory chain"
        );
        let raw = range(self.dirs, off, 24)?;
        let len = u32le(raw, 20)? as usize;
        let name = utf16(range(self.dirs, off + 24, len)?)?;
        let path = if root {
            ensure!(name.is_empty(), "RomFS root name must be empty");
            parent.to_path_buf()
        } else {
            safe_child(parent, &name)?
        };
        ensure!(
            self.destinations.insert(
                path.to_string_lossy()
                    .nfc()
                    .collect::<String>()
                    .to_ascii_uppercase()
            ),
            "Duplicate RomFS extraction path"
        );
        ensure_dir(&path)?;
        let mut f = u32le(raw, 12)? as usize;
        while f != NONE {
            f = self.file(f, &path)?;
        }
        let mut child = u32le(raw, 8)? as usize;
        while child != NONE {
            let sibling = u32le(self.dirs, child + 4)? as usize;
            self.directory(child, &path, depth + 1, false)?;
            child = sibling;
        }
        Ok(())
    }
    fn file(&mut self, off: usize, parent: &Path) -> Result<usize> {
        ensure!(
            self.seen_dirs.len() + self.seen_files.len() < MAX_ENTRIES
                && off.is_multiple_of(4)
                && self.seen_files.insert(off),
            "Cyclic, unaligned or oversized RomFS file chain"
        );
        let raw = range(self.files, off, 32)?;
        let name = utf16(range(self.files, off + 32, u32le(raw, 28)? as usize)?)?;
        let path = safe_child(parent, &name)?;
        ensure!(
            self.destinations.insert(
                path.to_string_lossy()
                    .nfc()
                    .collect::<String>()
                    .to_ascii_uppercase()
            ),
            "Duplicate RomFS extraction path"
        );
        let offset: usize = u64le(raw, 8)?.try_into()?;
        let size: usize = u64le(raw, 16)?.try_into()?;
        let start = self
            .data_offset
            .checked_add(offset)
            .context("RomFS file offset overflow")?;
        let bytes = range(self.data, start, size)?;
        fs::write(path, bytes)?;
        Ok(u32le(raw, 4)? as usize)
    }
}
