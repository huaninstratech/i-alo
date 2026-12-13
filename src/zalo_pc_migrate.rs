//! Auto-discovery, key recovery, SQLCipher v4 + WAL decryption, and full migration
//! from official Zalo PC databases (legacy unencrypted & 25.x/26.x SQLCipher v4) into `i-alo`.
//!
//! No secrets or real user messages are logged, hard-coded, or persisted in diagnostics.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use aes::cipher::{block_padding::NoPadding, BlockDecryptMut, KeyIvInit};
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::store::{
    extract_zalo_message_text_and_meta, pbkdf2_hmac_sha512, ImportReport, MessageStore,
    StoredMessage, StoredThread,
};

type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\x00";
const SQLCIPHER_PAGE_SIZE: usize = 4096;
const SQLCIPHER_RESERVE: usize = 80;
const SQLCIPHER_KDF_ITER: u32 = 256_000;
const LEVELDB_TABLE_MAGIC: &[u8; 8] = b"\x57\xfb\x80\x8b\x24\x75\x47\xdb";
const MAX_SNAPPY_BYTES: usize = 32 * 1024 * 1024;
const WAL_HEADER_SIZE: usize = 32;
const WAL_FRAME_HEADER_SIZE: usize = 24;

/// Set by the GUI's cancel button while migrating a Zalo PC database.
pub static ZALO_IMPORT_CANCEL: AtomicBool = AtomicBool::new(false);
/// True while a Zalo PC migration worker job is running.
pub static ZALO_IMPORT_RUNNING: AtomicBool = AtomicBool::new(false);

/// One discovered Zalo PC account database folder (or legacy standalone DB file).
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredZaloAccount {
    pub root_dir: PathBuf,
    pub account_id: String,
    pub index_db: Option<PathBuf>,
    pub message_dir: Option<PathBuf>,
    pub single_db_file: Option<PathBuf>,
    pub conv_db_count: usize,
    pub total_bytes: u64,
    pub encrypted: bool,
    pub key_available: bool,
    pub has_wal: bool,
    /// Passphrase verified against page 0 (never rendered in UI or printed in Debug).
    #[serde(skip)]
    pub matched_key: Option<String>,
    pub summary_label: String,
}

impl fmt::Debug for DiscoveredZaloAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveredZaloAccount")
            .field("root_dir", &self.root_dir)
            .field("account_id", &self.account_id)
            .field("conv_db_count", &self.conv_db_count)
            .field("total_bytes", &self.total_bytes)
            .field("encrypted", &self.encrypted)
            .field("key_available", &self.key_available)
            .field("has_wal", &self.has_wal)
            .field(
                "matched_key",
                &self.matched_key.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// Progress snapshot emitted while importing a discovered Zalo PC account.
#[derive(Debug, Clone, Default)]
pub struct ImportProgress {
    pub done_files: usize,
    pub total_files: usize,
    pub threads_imported: usize,
    pub messages_imported: usize,
    pub skipped_files: usize,
    pub current_label: String,
}

/// Read an unsigned LEB128 varint from `buf` starting at `pos`.
fn read_varint(buf: &[u8], pos: &mut usize) -> Option<usize> {
    let mut val: usize = 0;
    let mut shift: u32 = 0;
    while *pos < buf.len() {
        let b = buf[*pos];
        *pos += 1;
        let part = ((b & 0x7f) as usize).checked_shl(shift)?;
        val |= part;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        shift = shift.checked_add(7)?;
        if shift >= usize::BITS {
            return None;
        }
    }
    None
}

/// Decompress a raw Snappy block payload (SSTable data/index block format, no framing stream).
pub fn snappy_decompress(data: &[u8]) -> Result<Vec<u8>> {
    let mut pos = 0usize;
    let ulen =
        read_varint(data, &mut pos).ok_or_else(|| anyhow::anyhow!("invalid snappy header"))?;
    if ulen > MAX_SNAPPY_BYTES {
        anyhow::bail!("snappy uncompressed length exceeds safety cap");
    }
    let mut out = Vec::with_capacity(ulen);
    while pos < data.len() {
        let tag = data[pos];
        pos += 1;
        match tag & 0x03 {
            0 => {
                let len_bits = (tag >> 2) as usize;
                let lit_len = if len_bits < 60 {
                    len_bits + 1
                } else {
                    let extra_bytes = len_bits - 59;
                    if pos + extra_bytes > data.len() {
                        anyhow::bail!("truncated snappy literal length");
                    }
                    let mut len_val = 0usize;
                    for j in 0..extra_bytes {
                        len_val |= (data[pos + j] as usize) << (j * 8);
                    }
                    pos += extra_bytes;
                    len_val + 1
                };
                if pos + lit_len > data.len() || out.len() + lit_len > MAX_SNAPPY_BYTES {
                    anyhow::bail!("snappy literal out of bounds");
                }
                out.extend_from_slice(&data[pos..pos + lit_len]);
                pos += lit_len;
            }
            tag_type => {
                let (copy_len, offset) = match tag_type {
                    1 => {
                        if pos >= data.len() {
                            anyhow::bail!("truncated snappy copy-1");
                        }
                        let len = (((tag >> 2) & 0x07) as usize) + 4;
                        let off = (((tag & 0xe0) as usize) << 3) | (data[pos] as usize);
                        pos += 1;
                        (len, off)
                    }
                    2 => {
                        if pos + 2 > data.len() {
                            anyhow::bail!("truncated snappy copy-2");
                        }
                        let len = ((tag >> 2) as usize) + 1;
                        let off = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
                        pos += 2;
                        (len, off)
                    }
                    _ => {
                        if pos + 4 > data.len() {
                            anyhow::bail!("truncated snappy copy-4");
                        }
                        let len = ((tag >> 2) as usize) + 1;
                        let off = u32::from_le_bytes([
                            data[pos],
                            data[pos + 1],
                            data[pos + 2],
                            data[pos + 3],
                        ]) as usize;
                        pos += 4;
                        (len, off)
                    }
                };
                if offset == 0 || offset > out.len() || out.len() + copy_len > MAX_SNAPPY_BYTES {
                    anyhow::bail!("invalid snappy back-reference");
                }
                for _ in 0..copy_len {
                    let b = out[out.len() - offset];
                    out.push(b);
                }
            }
        }
    }
    Ok(out)
}

fn read_leveldb_block(raw: &[u8], off: usize, sz: usize) -> Option<Vec<u8>> {
    let end = off.checked_add(sz)?;
    if end.checked_add(5)? > raw.len() {
        return None;
    }
    let payload = &raw[off..end];
    match raw[end] {
        0 => Some(payload.to_vec()),
        1 => snappy_decompress(payload).ok(),
        _ => None,
    }
}

fn decode_leveldb_kv_block(block: &[u8], out: &mut Vec<(Vec<u8>, Vec<u8>)>) {
    if block.len() < 4 {
        return;
    }
    let n_restarts = u32::from_le_bytes([
        block[block.len() - 4],
        block[block.len() - 3],
        block[block.len() - 2],
        block[block.len() - 1],
    ]) as usize;
    let footer_bytes = 4usize.saturating_add(n_restarts.saturating_mul(4));
    if footer_bytes > block.len() {
        return;
    }
    let limit = block.len() - footer_bytes;
    let mut pos = 0usize;
    let mut prev_key: Vec<u8> = Vec::new();
    while pos < limit {
        let Some(shared) = read_varint(block, &mut pos) else {
            break;
        };
        let Some(non_shared) = read_varint(block, &mut pos) else {
            break;
        };
        let Some(val_len) = read_varint(block, &mut pos) else {
            break;
        };
        if shared > prev_key.len() || pos + non_shared + val_len > limit {
            break;
        }
        let mut full_key = Vec::with_capacity(shared + non_shared);
        full_key.extend_from_slice(&prev_key[..shared]);
        full_key.extend_from_slice(&block[pos..pos + non_shared]);
        pos += non_shared;
        let val = block[pos..pos + val_len].to_vec();
        pos += val_len;
        prev_key = full_key;
        if prev_key.len() > 8 && prev_key[prev_key.len() - 8] == 1 {
            out.push((prev_key[..prev_key.len() - 8].to_vec(), val));
        }
    }
}

/// Parse live `(user_key, value)` pairs from a Chromium LevelDB `.ldb` SSTable.
pub fn parse_ldb_kv_entries(raw: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    if raw.len() < 48 || &raw[raw.len() - 8..] != LEVELDB_TABLE_MAGIC {
        return out;
    }
    let mut pos = raw.len() - 48;
    if read_varint(raw, &mut pos).is_none() || read_varint(raw, &mut pos).is_none() {
        return out;
    }
    let Some(index_off) = read_varint(raw, &mut pos) else {
        return out;
    };
    let Some(index_sz) = read_varint(raw, &mut pos) else {
        return out;
    };
    let Some(index_blk) = read_leveldb_block(raw, index_off, index_sz) else {
        return out;
    };
    if index_blk.len() < 4 {
        return out;
    }
    let n_restarts = u32::from_le_bytes([
        index_blk[index_blk.len() - 4],
        index_blk[index_blk.len() - 3],
        index_blk[index_blk.len() - 2],
        index_blk[index_blk.len() - 1],
    ]) as usize;
    let footer_bytes = 4usize.saturating_add(n_restarts.saturating_mul(4));
    if footer_bytes > index_blk.len() {
        return out;
    }
    let limit = index_blk.len() - footer_bytes;
    let mut p = 0usize;
    while p < limit {
        if read_varint(&index_blk, &mut p).is_none() {
            break;
        }
        let Some(ns) = read_varint(&index_blk, &mut p) else {
            break;
        };
        let Some(vl) = read_varint(&index_blk, &mut p) else {
            break;
        };
        if p + ns + vl > limit {
            break;
        }
        p += ns;
        let handle = &index_blk[p..p + vl];
        p += vl;
        let mut hp = 0usize;
        if let (Some(boff), Some(bsz)) =
            (read_varint(handle, &mut hp), read_varint(handle, &mut hp))
        {
            if let Some(data_blk) = read_leveldb_block(raw, boff, bsz) {
                decode_leveldb_kv_block(&data_blk, &mut out);
            }
        }
    }
    out
}

fn decode_chromium_ls_value(val: &[u8]) -> Option<String> {
    let (&prefix, body) = val.split_first()?;
    match prefix {
        0 => {
            let mut units = Vec::with_capacity(body.len() / 2);
            for chunk in body.chunks_exact(2) {
                units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
            Some(String::from_utf16_lossy(&units))
        }
        1 => Some(body.iter().map(|&b| b as char).collect()),
        _ => None,
    }
}

fn extract_ecrp_from_log_bytes(raw: &[u8], slots: &mut BTreeMap<String, BTreeMap<String, String>>) {
    let utf16_pat: Vec<u8> = "z_ecrp_"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut pos = 0usize;
    while let Some(rel) = raw[pos..]
        .windows(utf16_pat.len())
        .position(|w| w == utf16_pat.as_slice())
    {
        let start = pos + rel + utf16_pat.len();
        pos = start;
        let mut chars = String::new();
        for chunk in raw[start..].chunks_exact(2).take(256) {
            let u = u16::from_le_bytes([chunk[0], chunk[1]]);
            if u == 0 {
                break;
            }
            if let Some(ch) = char::from_u32(u as u32) {
                chars.push(ch);
            }
        }
        if chars.chars().count() >= 20 {
            let slot_entry = slots.entry(format!("log_{pos}")).or_default();
            slot_entry.insert("list_recent_g_search_v2".to_string(), chars);
        }
    }
}

/// Extract per-slot `z_ecrp_` ciphertexts from a LevelDB directory (`*.ldb` SSTables and `*.log`).
pub fn extract_zalo_ecrp_slots(ldb_dir: &Path) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut slots: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(ldb_dir) else {
        return slots;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    files.sort();
    for path in files {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let Ok(raw) = std::fs::read(&path) else {
            continue;
        };
        if ext == "ldb" {
            for (k, v) in parse_ldb_kv_entries(&raw) {
                let Some(sep) = k.windows(2).position(|w| w == [0, 1]) else {
                    continue;
                };
                let item_name = String::from_utf8_lossy(&k[sep + 2..]);
                let Some((slot, sub)) = item_name.split_once('_') else {
                    continue;
                };
                if !slot.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let Some(decoded) = decode_chromium_ls_value(&v) else {
                    continue;
                };
                if let Some(cipher) = decoded.strip_prefix("z_ecrp_") {
                    slots
                        .entry(slot.to_string())
                        .or_default()
                        .insert(sub.to_string(), cipher.to_string());
                }
            }
        } else if ext == "log" {
            extract_ecrp_from_log_bytes(&raw, &mut slots);
        }
    }
    slots
}

fn apply_known_crib(
    cands: &mut [HashSet<u8>; 32],
    ct_units: &[u16],
    offset: usize,
    plaintext: &str,
) -> bool {
    let pt_bytes = plaintext.as_bytes();
    if offset + pt_bytes.len() > ct_units.len() {
        return false;
    }
    for (j, &pt) in pt_bytes.iter().enumerate() {
        let ct = ct_units[offset + j];
        if ct >= 128 {
            return false;
        }
        let kch = (ct as u8) ^ pt;
        let pos = (offset + j) % 32;
        if !cands[pos].contains(&kch) {
            return false;
        }
    }
    for (j, &pt) in pt_bytes.iter().enumerate() {
        let kch = (ct_units[offset + j] as u8) ^ pt;
        let pos = (offset + j) % 32;
        cands[pos].clear();
        cands[pos].insert(kch);
    }
    true
}

fn recover_key_from_slot_map(sub_map: &BTreeMap<String, String>) -> Option<String> {
    let hex_chars: HashSet<u8> = b"0123456789abcdef".iter().copied().collect();
    let mut cands: [HashSet<u8>; 32] = std::array::from_fn(|_| hex_chars.clone());
    let encoded_items: Vec<(&str, Vec<u16>)> = sub_map
        .iter()
        .map(|(k, v)| (k.as_str(), v.encode_utf16().collect::<Vec<u16>>()))
        .collect();

    for (_, ct) in &encoded_items {
        for (i, &code) in ct.iter().enumerate() {
            if code < 128 {
                let pos = i % 32;
                let filtered: HashSet<u8> = cands[pos]
                    .iter()
                    .copied()
                    .filter(|&k| {
                        let p = (code as u8) ^ k;
                        (32..=126).contains(&p)
                    })
                    .collect();
                if !filtered.is_empty() {
                    cands[pos] = filtered;
                }
            }
        }
    }

    if let Some((_, citk)) = encoded_items.iter().find(|(k, _)| *k == "citk") {
        if citk.len() == 4 {
            apply_known_crib(&mut cands, citk, 0, "citv");
        }
    }
    for tkey in ["last-time-renew-session", "ttl-v1-saved"] {
        if let Some((_, ts_ct)) = encoded_items.iter().find(|(k, _)| *k == tkey) {
            if ts_ct.len() == 13 {
                for (i, &code) in ts_ct.iter().enumerate() {
                    if code < 128 {
                        let filtered: HashSet<u8> = cands[i]
                            .iter()
                            .copied()
                            .filter(|&k| ((code as u8) ^ k).is_ascii_digit())
                            .collect();
                        if !filtered.is_empty() {
                            cands[i] = filtered;
                        }
                    }
                }
            }
        }
    }
    if let Some((_, fas)) = encoded_items.iter().find(|(k, _)| *k == "fas") {
        for pref in ["[{\"k\":\"", "[{\"k\":", "[]"] {
            if apply_known_crib(&mut cands, fas, 0, pref) {
                break;
            }
        }
    }
    if let Some((_, lrg)) = encoded_items
        .iter()
        .find(|(k, _)| *k == "list_recent_g_search_v2")
    {
        if !apply_known_crib(&mut cands, lrg, 0, "{\"list_recent\":[{\"")
            && !apply_known_crib(&mut cands, lrg, 0, "{\"list_recent\":[")
            && apply_known_crib(&mut cands, lrg, 0, "{\"version\":")
        {
            for vlen in 1..=4 {
                if apply_known_crib(&mut cands, lrg, 11 + vlen, ",\"list_recent\":[{\"")
                    || apply_known_crib(&mut cands, lrg, 11 + vlen, ",\"list_recent\":[")
                {
                    break;
                }
            }
        }
    }

    let json_cribs = [
        "\"list_recent\":[",
        "\"version\":",
        ",\"v\":\"https://",
        "\",\"v\":\"",
        "\"},{\"k\":\"",
        "\",\"k\":\"",
        "\",\"displayName\":\"",
        "\"displayName\":\"",
        "\",\"avatar\":\"",
        "\"avatar\":\"",
        "\",\"userId\":\"",
        "\"userId\":\"",
        "\",\"timestamp\":",
        "\"timestamp\":",
        "\",\"globalId\":\"",
        "\"globalId\":\"",
        "\"keyVersion\":",
        "\"masterKey\":\"",
        "\"createdTime\":",
    ];
    for _ in 0..3 {
        for (_, ct) in &encoded_items {
            if ct.len() < 20 {
                continue;
            }
            for crib in json_cribs {
                let pb = crib.as_bytes();
                if ct.len() < pb.len() {
                    continue;
                }
                for off in 0..=ct.len() - pb.len() {
                    let mut fixed_matches = 0usize;
                    let mut ok = true;
                    let mut local: HashMap<usize, u8> = HashMap::new();
                    for (j, &pt) in pb.iter().enumerate() {
                        let c = ct[off + j];
                        if c >= 128 {
                            ok = false;
                            break;
                        }
                        let pos = (off + j) % 32;
                        let kch = (c as u8) ^ pt;
                        if !cands[pos].contains(&kch) {
                            ok = false;
                            break;
                        }
                        if let Some(&prev) = local.get(&pos) {
                            if prev != kch {
                                ok = false;
                                break;
                            }
                        } else {
                            local.insert(pos, kch);
                        }
                        if cands[pos].len() == 1 {
                            fixed_matches += 1;
                        }
                    }
                    if ok && fixed_matches >= 6 {
                        for (pos, kch) in local {
                            cands[pos].clear();
                            cands[pos].insert(kch);
                        }
                    }
                }
            }
        }
    }

    let mut key = String::with_capacity(32);
    for (pos, slot_cands) in cands.iter().enumerate() {
        if slot_cands.len() == 1 {
            if let Some(&k) = slot_cands.iter().next() {
                key.push(k as char);
                continue;
            }
        }
        let best = slot_cands.iter().copied().max_by_key(|&k| {
            let mut score: i64 = 0;
            for (_, ct) in &encoded_items {
                for &code in ct.iter().skip(pos).step_by(32) {
                    if code < 128 {
                        let ch = (code as u8) ^ k;
                        if b"\":,{}[]0123456789".contains(&ch) {
                            score += 2;
                        } else if ch.is_ascii_alphanumeric() || b"._-/".contains(&ch) {
                            score += 1;
                        } else {
                            score -= 5;
                        }
                    }
                }
            }
            score
        })?;
        key.push(best as char);
    }

    let key_bytes = key.as_bytes();
    let json_or_citk_valid = encoded_items.iter().any(|(name, ct)| {
        let plain: String = ct
            .iter()
            .enumerate()
            .filter_map(|(i, &u)| char::from_u32((u as u32) ^ (key_bytes[i % 32] as u32)))
            .collect();
        if *name == "citk" {
            plain == "citv"
        } else {
            serde_json::from_str::<serde_json::Value>(&plain).is_ok()
        }
    });
    json_or_citk_valid.then_some(key)
}

/// Recover all candidate 32-char hex `dkey`s from a parsed slot table.
pub fn recover_keys_from_slots(slots: &BTreeMap<String, BTreeMap<String, String>>) -> Vec<String> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    for sub_map in slots.values() {
        if let Some(k) = recover_key_from_slot_map(sub_map) {
            if seen.insert(k.clone()) {
                keys.push(k);
            }
        }
    }
    keys
}

/// Scan `<root>/Partitions/zalo/Local Storage/leveldb` and `<root>/Local Storage/leveldb`
/// for all 32-char hex `dkey`s present on disk.
pub fn recover_zalo_localstorage_keys(root: &Path) -> Vec<String> {
    let mut all_keys = Vec::new();
    let mut seen = HashSet::new();
    let mut candidate_dirs = vec![
        root.join("Partitions")
            .join("zalo")
            .join("Local Storage")
            .join("leveldb"),
        root.join("Local Storage").join("leveldb"),
    ];
    if let Some(parent) = root.parent() {
        candidate_dirs.push(
            parent
                .join("Partitions")
                .join("zalo")
                .join("Local Storage")
                .join("leveldb"),
        );
        if let Some(gp) = parent.parent() {
            candidate_dirs.push(
                gp.join("Partitions")
                    .join("zalo")
                    .join("Local Storage")
                    .join("leveldb"),
            );
            if let Some(ggp) = gp.parent() {
                candidate_dirs.push(
                    ggp.join("Partitions")
                        .join("zalo")
                        .join("Local Storage")
                        .join("leveldb"),
                );
            }
        }
    }
    for dir in candidate_dirs {
        if !dir.is_dir() {
            continue;
        }
        let slots = extract_zalo_ecrp_slots(&dir);
        for key in recover_keys_from_slots(&slots) {
            if seen.insert(key.clone()) {
                all_keys.push(key);
            }
        }
    }
    all_keys
}

fn decrypt_sqlcipher_page(
    derived_key: &[u8; 32],
    page: &[u8],
    is_page_zero: bool,
) -> Option<Vec<u8>> {
    if page.len() != SQLCIPHER_PAGE_SIZE {
        return None;
    }
    let iv_start = SQLCIPHER_PAGE_SIZE - SQLCIPHER_RESERVE;
    let iv = &page[iv_start..iv_start + 16];
    let body_start = if is_page_zero { 16 } else { 0 };
    let mut dec_buf = page[body_start..iv_start].to_vec();
    let decryptor = Aes256CbcDec::new(derived_key.into(), iv.into());
    decryptor
        .decrypt_padded_mut::<NoPadding>(&mut dec_buf)
        .ok()?;
    if is_page_zero
        && (dec_buf.len() < 16
            || dec_buf[0] != 0x10
            || dec_buf[1] != 0x00
            || dec_buf[5] != 0x40
            || dec_buf[6] != 0x20
            || dec_buf[7] != 0x20)
    {
        return None;
    }
    let mut full_page = Vec::with_capacity(SQLCIPHER_PAGE_SIZE);
    if is_page_zero {
        full_page.extend_from_slice(SQLITE_MAGIC);
    }
    full_page.extend_from_slice(&dec_buf);
    full_page.resize(SQLCIPHER_PAGE_SIZE, 0);
    Some(full_page)
}

fn apply_encrypted_wal_frames(out: &mut Vec<u8>, wal: &[u8], derived_key: &[u8; 32]) -> Option<()> {
    if wal.len() < WAL_HEADER_SIZE {
        return None;
    }
    let magic = u32::from_be_bytes([wal[0], wal[1], wal[2], wal[3]]);
    if magic != 0x377f_0682 && magic != 0x377f_0683 {
        return None;
    }
    let page_size = u32::from_be_bytes([wal[8], wal[9], wal[10], wal[11]]) as usize;
    if page_size != SQLCIPHER_PAGE_SIZE {
        return None;
    }
    let hdr_salt1 = &wal[16..20];
    let hdr_salt2 = &wal[20..24];
    let frame_stride = WAL_FRAME_HEADER_SIZE + page_size;
    let mut frames: Vec<(u32, u32, &[u8])> = Vec::new();
    let mut last_commit_end = 0usize;
    let mut offset = WAL_HEADER_SIZE;
    while offset + frame_stride <= wal.len() {
        let fh = &wal[offset..offset + WAL_FRAME_HEADER_SIZE];
        if &fh[8..12] != hdr_salt1 || &fh[12..16] != hdr_salt2 {
            break;
        }
        let pgno = u32::from_be_bytes([fh[0], fh[1], fh[2], fh[3]]);
        let db_size_after_commit = u32::from_be_bytes([fh[4], fh[5], fh[6], fh[7]]);
        let page_slice = &wal[offset + WAL_FRAME_HEADER_SIZE..offset + frame_stride];
        if pgno == 0 {
            break;
        }
        frames.push((pgno, db_size_after_commit, page_slice));
        if db_size_after_commit > 0 {
            last_commit_end = frames.len();
        }
        offset += frame_stride;
    }
    if last_commit_end == 0 {
        return Some(());
    }
    let mut final_db_pages = 0usize;
    for &(pgno, db_size_after_commit, page_slice) in &frames[..last_commit_end] {
        let Some(dec_page) = decrypt_sqlcipher_page(derived_key, page_slice, pgno == 1) else {
            return None;
        };
        let target_start = (pgno as usize - 1) * SQLCIPHER_PAGE_SIZE;
        let target_end = target_start + SQLCIPHER_PAGE_SIZE;
        if out.len() < target_end {
            out.resize(target_end, 0);
        }
        out[target_start..target_end].copy_from_slice(&dec_page);
        if db_size_after_commit > 0 {
            final_db_pages = db_size_after_commit as usize;
        }
    }
    if final_db_pages > 0 {
        out.resize(final_db_pages * SQLCIPHER_PAGE_SIZE, 0);
    }
    Some(())
}

/// Decrypt a SQLCipher v4 database (and overlay any committed frames from its sibling `-wal` file).
/// Returns plaintext SQLite bytes unchanged if `db_bytes` already starts with `SQLite format 3\0`.
pub fn decrypt_sqlcipher_v4_with_wal(
    db_bytes: &[u8],
    wal_bytes: Option<&[u8]>,
    passphrase: &[u8],
) -> Option<Vec<u8>> {
    if db_bytes.len() >= SQLITE_MAGIC.len() && db_bytes.starts_with(SQLITE_MAGIC) {
        return Some(db_bytes.to_vec());
    }
    if db_bytes.len() < SQLCIPHER_PAGE_SIZE {
        return None;
    }
    let salt = &db_bytes[0..16];
    let mut derived_key = [0u8; 32];
    pbkdf2_hmac_sha512(passphrase, salt, SQLCIPHER_KDF_ITER, &mut derived_key);

    let num_pages = db_bytes.len() / SQLCIPHER_PAGE_SIZE;
    if num_pages == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(num_pages * SQLCIPHER_PAGE_SIZE);
    for p in 0..num_pages {
        let page = &db_bytes[p * SQLCIPHER_PAGE_SIZE..(p + 1) * SQLCIPHER_PAGE_SIZE];
        let dec = decrypt_sqlcipher_page(&derived_key, page, p == 0)?;
        out.extend_from_slice(&dec);
    }
    if let Some(wal) = wal_bytes {
        let _ = apply_encrypted_wal_frames(&mut out, wal, &derived_key);
    }
    Some(out)
}

fn read_sibling_wal(db_path: &Path) -> Option<Vec<u8>> {
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_path = PathBuf::from(wal_os);
    wal_path
        .is_file()
        .then(|| std::fs::read(&wal_path).ok())
        .flatten()
}

fn page0_matches_key(db_bytes: &[u8], key: &str) -> bool {
    if db_bytes.starts_with(SQLITE_MAGIC) {
        return true;
    }
    if db_bytes.len() < SQLCIPHER_PAGE_SIZE {
        return false;
    }
    let salt = &db_bytes[0..16];
    let mut derived_key = [0u8; 32];
    pbkdf2_hmac_sha512(key.as_bytes(), salt, SQLCIPHER_KDF_ITER, &mut derived_key);
    decrypt_sqlcipher_page(&derived_key, &db_bytes[0..SQLCIPHER_PAGE_SIZE], true).is_some()
}

fn verify_candidate_key(sample_db: Option<&Path>, keys: &[String]) -> (bool, Option<String>) {
    let Some(path) = sample_db else {
        return (false, None);
    };
    let Ok(bytes) = read_head_page(path) else {
        return (false, None);
    };
    if bytes.starts_with(SQLITE_MAGIC) {
        return (false, None);
    }
    for key in keys {
        if !key.is_empty() && page0_matches_key(&bytes, key) {
            return (true, Some(key.clone()));
        }
    }
    (true, None)
}

fn read_head_page(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; SQLCIPHER_PAGE_SIZE];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

/// Default Zalo PC data directories to inspect automatically across desktop OSes.
pub fn default_zalo_data_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            out.push(PathBuf::from(&appdata).join("ZaloData"));
            out.push(PathBuf::from(&appdata).join("ZaloPC"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            out.push(PathBuf::from(&local).join("ZaloPC"));
            out.push(PathBuf::from(&local).join("ZaloData"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let app_sup = PathBuf::from(&home)
                .join("Library")
                .join("Application Support");
            out.push(app_sup.join("ZaloData"));
            out.push(app_sup.join("ZaloPC"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(&home);
            out.push(h.join(".config").join("ZaloData"));
            out.push(h.join(".local").join("share").join("ZaloData"));
        }
    }
    let mut dedup = Vec::new();
    for p in out {
        if !dedup.contains(&p) {
            dedup.push(p);
        }
    }
    dedup
}

fn format_size_short(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes >= GB as u64 {
        format!("{:.1} GB", bytes as f64 / GB)
    } else if bytes >= MB as u64 {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

fn build_account_summary(acct: &DiscoveredZaloAccount) -> String {
    let tail: String = if acct.account_id.len() > 6 {
        let chars: Vec<char> = acct.account_id.chars().collect();
        let skip = chars.len().saturating_sub(6);
        format!("…{}", chars[skip..].iter().collect::<String>())
    } else {
        acct.account_id.clone()
    };
    let status = if !acct.encrypted {
        "Không mã hóa · Sẵn sàng nhập"
    } else if acct.key_available {
        "Đã tự khôi phục khóa · Sẵn sàng giải mã"
    } else {
        "Có mã hóa SQLCipher · Thiếu khóa giải mã"
    };
    if acct.single_db_file.is_some() {
        format!(
            "Tệp DB {} ({}) · {}",
            acct.account_id,
            format_size_short(acct.total_bytes),
            status
        )
    } else {
        format!(
            "Tài khoản Zalo {tail} · {} hội thoại ({}) · {}",
            acct.conv_db_count,
            format_size_short(acct.total_bytes),
            status
        )
    }
}

fn inspect_account_core_dir(
    root_dir: &Path,
    account_id: &str,
    core_dir: &Path,
    candidate_keys: &[String],
) -> Option<DiscoveredZaloAccount> {
    let idx = core_dir.join("Index.db");
    let index_db = idx.is_file().then_some(idx);
    let msg_d = core_dir.join("Message");
    let message_dir = msg_d.is_dir().then_some(msg_d);
    if index_db.is_none() && message_dir.is_none() {
        return None;
    }

    let mut conv_db_count = 0usize;
    let mut total_bytes = index_db
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or(0, |m| m.len());
    let mut first_msg_db: Option<PathBuf> = None;
    let mut has_wal = index_db
        .as_ref()
        .is_some_and(|p| p.with_extension("db-wal").is_file());

    if let Some(ref mdir) = message_dir {
        if let Ok(entries) = std::fs::read_dir(mdir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if ext == "db" {
                    conv_db_count += 1;
                    if let Ok(meta) = std::fs::metadata(&p) {
                        total_bytes = total_bytes.saturating_add(meta.len());
                    }
                    if first_msg_db.is_none() {
                        first_msg_db = Some(p);
                    }
                } else if ext == "db-wal" {
                    has_wal = true;
                    if let Ok(meta) = std::fs::metadata(&p) {
                        total_bytes = total_bytes.saturating_add(meta.len());
                    }
                }
            }
        }
    }

    if conv_db_count == 0 && index_db.is_none() {
        return None;
    }

    let sample_db = index_db.as_deref().or(first_msg_db.as_deref());
    let (encrypted, matched_key) = verify_candidate_key(sample_db, candidate_keys);
    let key_available = !encrypted || matched_key.is_some();

    let mut acct = DiscoveredZaloAccount {
        root_dir: root_dir.to_path_buf(),
        account_id: account_id.to_string(),
        index_db,
        message_dir,
        single_db_file: None,
        conv_db_count,
        total_bytes,
        encrypted,
        key_available,
        has_wal,
        matched_key,
        summary_label: String::new(),
    };
    acct.summary_label = build_account_summary(&acct);
    Some(acct)
}

/// Scan an explicit path (`ZaloData` root, `_production`, account folder, `Core`, `Message`, or a `.db` file).
pub fn scan_zalo_pc_path(path: &Path, extra_keys: &[String]) -> Result<Vec<DiscoveredZaloAccount>> {
    if !path.exists() {
        anyhow::bail!("Đường dẫn không tồn tại: {}", path.display());
    }
    let mut keys = Vec::new();
    for k in extra_keys {
        let trimmed = k.trim();
        if !trimmed.is_empty() && !keys.contains(&trimmed.to_string()) {
            keys.push(trimmed.to_string());
        }
    }
    for k in recover_zalo_localstorage_keys(path) {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }

    let mut found = Vec::new();
    if path.is_file() {
        let total_bytes = std::fs::metadata(path).map_or(0, |m| m.len());
        let has_wal = read_sibling_wal(path).is_some();
        let (encrypted, matched_key) = verify_candidate_key(Some(path), &keys);
        let key_available = !encrypted || matched_key.is_some();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("legacy.db")
            .to_string();
        let mut acct = DiscoveredZaloAccount {
            root_dir: path.parent().unwrap_or(path).to_path_buf(),
            account_id: name,
            index_db: None,
            message_dir: None,
            single_db_file: Some(path.to_path_buf()),
            conv_db_count: 1,
            total_bytes,
            encrypted,
            key_available,
            has_wal,
            matched_key,
            summary_label: String::new(),
        };
        acct.summary_label = build_account_summary(&acct);
        found.push(acct);
        return Ok(found);
    }

    let prod = path.join("Database").join("_production");
    let prod_roots = if prod.is_dir() {
        vec![prod]
    } else if path.file_name().and_then(|n| n.to_str()) == Some("_production") {
        vec![path.to_path_buf()]
    } else {
        Vec::new()
    };

    for prod_dir in prod_roots {
        if let Ok(entries) = std::fs::read_dir(&prod_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let uid = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();
                let core = p.join("Core");
                if core.is_dir() {
                    if let Some(acct) = inspect_account_core_dir(path, &uid, &core, &keys) {
                        found.push(acct);
                    }
                }
            }
        }
    }

    if found.is_empty() && path.join("Core").is_dir() {
        let uid = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("zalo_pc")
            .to_string();
        if let Some(acct) = inspect_account_core_dir(path, &uid, &path.join("Core"), &keys) {
            found.push(acct);
        }
    }

    if found.is_empty() && (path.join("Message").is_dir() || path.join("Index.db").is_file()) {
        let uid = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("zalo_pc")
            .to_string();
        if let Some(acct) = inspect_account_core_dir(path, &uid, path, &keys) {
            found.push(acct);
        }
    }

    if found.is_empty() {
        if let Ok(entries) = std::fs::read_dir(path) {
            let mut db_files: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                            matches!(e.to_ascii_lowercase().as_str(), "db" | "sqlite" | "sqlite3")
                        })
                })
                .collect();
            db_files.sort();
            if !db_files.is_empty() {
                let sample = db_files.first().map(PathBuf::as_path);
                let (encrypted, matched_key) = verify_candidate_key(sample, &keys);
                let total_bytes: u64 = db_files
                    .iter()
                    .filter_map(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len())
                    .sum();
                let uid = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("legacy")
                    .to_string();
                let mut acct = DiscoveredZaloAccount {
                    root_dir: path.to_path_buf(),
                    account_id: uid,
                    index_db: None,
                    message_dir: Some(path.to_path_buf()),
                    single_db_file: None,
                    conv_db_count: db_files.len(),
                    total_bytes,
                    encrypted,
                    key_available: !encrypted || matched_key.is_some(),
                    has_wal: db_files.iter().any(|p| read_sibling_wal(p).is_some()),
                    matched_key,
                    summary_label: String::new(),
                };
                acct.summary_label = build_account_summary(&acct);
                found.push(acct);
            }
        }
    }

    found.sort_by(|a, b| b.conv_db_count.cmp(&a.conv_db_count));
    Ok(found)
}

/// Automatically scan all standard Zalo PC folders on this computer.
pub fn discover_zalo_pc_sources(extra_keys: &[String]) -> Vec<DiscoveredZaloAccount> {
    let mut results = Vec::new();
    let mut seen_ids: HashSet<(PathBuf, String)> = HashSet::new();
    for dir in default_zalo_data_candidates() {
        if !dir.is_dir() {
            continue;
        }
        if let Ok(found) = scan_zalo_pc_path(&dir, extra_keys) {
            for acct in found {
                let key = (acct.root_dir.clone(), acct.account_id.clone());
                if seen_ids.insert(key) {
                    results.push(acct);
                }
            }
        }
    }
    results.sort_by(|a, b| b.conv_db_count.cmp(&a.conv_db_count));
    results
}

/// Map official Zalo PC numeric `msgType` to `i-alo` canonical `msg_type`.
pub fn map_zalo_pc_msg_type(
    mtype: i64,
    text: &str,
    meta: &serde_json::Map<String, serde_json::Value>,
) -> &'static str {
    if meta.get("call_bubble").and_then(|v| v.as_bool()) == Some(true) {
        return "chat.ecall";
    }
    match mtype {
        1 => "webchat",
        2 | 11 | 101 | 2503 => "chat.photo",
        3 => "chat.voice",
        4 | 13 | 401..=404 | 602 | 2502 => "chat.sticker",
        5 => "chat.doodle",
        6 => {
            if meta.contains_key("link_url") {
                "chat.link"
            } else {
                "chat.recommended"
            }
        }
        7 => "chat.gif",
        17 => "chat.location.new",
        18 => "chat.video.msg",
        19 | 23 | 24 => "share.file",
        20 => "chat.undo",
        21 => "chat.list.action",
        25 => "chat.ecard",
        26 => "group.poll",
        -27 => "chat.delete.everyone",
        52 | 53 => "chat.zinstant",
        601 => "chat.ecall",
        1805 => "chat.link",
        2506 | 2507 => "chat.todo",
        _ => {
            if text == "[Nhãn dán]" {
                "chat.sticker"
            } else if meta.contains_key("link_url") {
                "chat.link"
            } else {
                "webchat"
            }
        }
    }
}

fn looks_like_plaintext_zalo_payload(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    if (t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')) {
        if serde_json::from_str::<serde_json::Value>(t).is_ok() {
            return true;
        }
    }
    if let Ok(serde_json::Value::String(inner)) = serde_json::from_str::<serde_json::Value>(t) {
        let it = inner.trim();
        if (it.starts_with('{') && it.ends_with('}'))
            || (it.starts_with('[') && it.ends_with(']'))
            || it.is_empty()
        {
            return true;
        }
    }
    false
}

/// Decode a Zalo PC `message` column value (supports both plaintext JSON/text and `BasicEncryption` XOR).
pub fn decode_zalo_row_payload(
    raw: &str,
    key: &str,
    mtype: i64,
) -> (String, serde_json::Map<String, serde_json::Value>) {
    if raw.is_empty() {
        return (String::new(), serde_json::Map::new());
    }
    let unwrapped =
        if let Ok(serde_json::Value::String(s)) = serde_json::from_str::<serde_json::Value>(raw) {
            s
        } else {
            raw.to_string()
        };

    if !key.is_empty() {
        let key_units: Vec<u16> = key.encode_utf16().collect();
        if !key_units.is_empty() {
            let xored_units: Vec<u16> = unwrapped
                .encode_utf16()
                .enumerate()
                .map(|(i, c)| c ^ key_units[i % key_units.len()])
                .collect();
            let xored = String::from_utf16_lossy(&xored_units);
            let xor_is_valid_json = serde_json::from_str::<serde_json::Value>(xored.trim()).is_ok();
            let xor_is_clean_text = !xored
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
            if xor_is_valid_json
                || (!looks_like_plaintext_zalo_payload(&unwrapped) && xor_is_clean_text)
            {
                return extract_zalo_message_text_and_meta(&xored, mtype);
            }
        }
    }

    extract_zalo_message_text_and_meta(&unwrapped, mtype)
}

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info(\"{table}\")")) else {
        return cols;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) else {
        return cols;
    };
    for c in rows.flatten() {
        cols.insert(c);
    }
    cols
}

/// Strip Zalo PC's leading `'g'` group prefix (`g12345` -> `("12345", true)`) so imported
/// group threads merge cleanly into `i-alo`'s canonical numeric group IDs.
pub fn normalize_zalo_pc_thread_id(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix('g')
        .or_else(|| trimmed.strip_prefix('G'))
    {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return (rest.to_string(), true);
        }
    }
    (trimmed.to_string(), false)
}

/// Populate `thread_id -> (display_name, is_group)` from a decrypted Zalo PC `Index.db`.
pub fn query_names_from_index_db(
    conn: &Connection,
    out: &mut HashMap<String, (String, bool)>,
) -> Result<()> {
    for (table, is_group) in [
        ("friends_info", false),
        ("friend", false),
        ("group", true),
        ("group_info", true),
        ("conversation", false),
    ] {
        let cols = table_columns(conn, table);
        if cols.is_empty() || !cols.contains("userId") {
            continue;
        }
        let has_display = cols.contains("displayName");
        let has_zalo = cols.contains("zaloName");
        let has_name = cols.contains("name");
        let has_is_group = cols.contains("isGroup");
        let name_expr = match (has_display, has_zalo, has_name) {
            (true, true, _) => {
                "COALESCE(NULLIF(TRIM(displayName), ''), NULLIF(TRIM(zaloName), ''), '')"
            }
            (true, false, false) => "COALESCE(NULLIF(TRIM(displayName), ''), '')",
            (true, false, true) => {
                "COALESCE(NULLIF(TRIM(displayName), ''), NULLIF(TRIM(name), ''), '')"
            }
            (false, false, true) => "COALESCE(NULLIF(TRIM(name), ''), '')",
            (false, true, _) => "COALESCE(NULLIF(TRIM(zaloName), ''), '')",
            (false, false, false) => continue,
        };
        let grp_expr = if has_is_group {
            "COALESCE(isGroup, 0)"
        } else if is_group {
            "1"
        } else {
            "0"
        };
        let sql = format!("SELECT CAST(userId AS TEXT), {name_expr}, {grp_expr} FROM \"{table}\"");
        if let Ok(mut stmt) = conn.prepare(&sql) {
            let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0).unwrap_or_default(),
                    r.get::<_, String>(1).unwrap_or_default(),
                    r.get::<_, i64>(2).unwrap_or(0) != 0,
                ))
            }) else {
                continue;
            };
            for (uid, name, row_is_group) in rows.flatten() {
                if uid.is_empty() || name.is_empty() {
                    continue;
                }
                let (norm_uid, uid_is_group) = normalize_zalo_pc_thread_id(&uid);
                let grp = row_is_group || uid_is_group || is_group;
                out.entry(norm_uid.clone())
                    .or_insert_with(|| (name.clone(), grp));
                if grp {
                    out.entry(format!("g{norm_uid}"))
                        .or_insert_with(|| (name, true));
                }
            }
        }
    }
    Ok(())
}

struct ParsedThreadBatch {
    label: String,
    threads: HashMap<String, (String, bool, i64)>,
    messages: Vec<StoredMessage>,
}

fn parse_zalo_message_conn(
    src_conn: &Connection,
    default_thread_id: &str,
    account_id: &str,
    id_to_name: &HashMap<String, (String, bool)>,
    cipher_key: &str,
    label: &str,
) -> Option<ParsedThreadBatch> {
    let cols = table_columns(src_conn, "message");
    if cols.is_empty() {
        return None;
    }
    let col_or = |name: &str, fallback: &str| -> String {
        if cols.contains(name) {
            format!("CAST(\"{name}\" AS TEXT)")
        } else {
            fallback.to_string()
        }
    };
    let msg_id_col = col_or("msgId", "''");
    let cli_col = col_or("cliMsgId", "''");
    let from_col = col_or("fromUid", "''");
    let to_col = col_or("toUid", "''");
    let dname_col = col_or("dName", "''");
    let mtype_col = if cols.contains("msgType") {
        "COALESCE(msgType, 1)".to_string()
    } else {
        "1".to_string()
    };
    let ts_col = if cols.contains("sendDttm") {
        "CAST(sendDttm AS TEXT)"
    } else if cols.contains("ts") {
        "CAST(ts AS TEXT)"
    } else if cols.contains("timestamp") {
        "CAST(timestamp AS TEXT)"
    } else {
        "'0'"
    };
    let msg_col = if cols.contains("message") {
        "CAST(message AS TEXT)"
    } else if cols.contains("content") {
        "CAST(content AS TEXT)"
    } else {
        "''"
    };
    let quote_col = if cols.contains("quote") {
        "CAST(quote AS TEXT)"
    } else {
        "NULL"
    };

    let sql = format!(
        "SELECT {msg_id_col}, {cli_col}, {from_col}, {to_col}, {dname_col}, {mtype_col}, {ts_col}, {msg_col}, {quote_col} \
         FROM message ORDER BY CAST({ts_col} AS INTEGER) ASC"
    );
    let mut stmt = src_conn.prepare(&sql).ok()?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0).unwrap_or_default(),
                row.get::<_, String>(1).unwrap_or_default(),
                row.get::<_, String>(2).unwrap_or_default(),
                row.get::<_, String>(3).unwrap_or_default(),
                row.get::<_, String>(4).unwrap_or_default(),
                row.get::<_, i64>(5).unwrap_or(1),
                row.get::<_, String>(6).unwrap_or_default(),
                row.get::<_, String>(7).unwrap_or_default(),
                row.get::<_, Option<String>>(8).unwrap_or_default(),
            ))
        })
        .ok()?;

    let per_conv_file = !default_thread_id.is_empty()
        && default_thread_id != "stranger_box"
        && (default_thread_id.bytes().all(|b| b.is_ascii_digit())
            || default_thread_id
                .strip_prefix('g')
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())));

    let mut threads: HashMap<String, (String, bool, i64)> = HashMap::new();
    let mut messages = Vec::new();
    for (idx, r) in rows.flatten().enumerate() {
        let (msg_id, cli_msg_id, from_uid, to_uid, dname, mtype, send_dttm, raw_msg, quote_opt) = r;
        let ts: i64 = send_dttm.trim().parse().unwrap_or(0);
        let is_outgoing = from_uid == "0"
            || from_uid.is_empty()
            || (!account_id.is_empty() && from_uid == account_id);

        let raw_tid = if per_conv_file {
            default_thread_id.to_string()
        } else if !to_uid.is_empty() && to_uid != account_id && to_uid != "0" {
            to_uid.clone()
        } else if !from_uid.is_empty() && from_uid != "0" && from_uid != account_id {
            from_uid.clone()
        } else if !default_thread_id.is_empty() {
            default_thread_id.to_string()
        } else {
            continue;
        };
        let (tid, tid_is_group) = normalize_zalo_pc_thread_id(&raw_tid);

        let (t_name, is_group) = id_to_name
            .get(&tid)
            .or_else(|| id_to_name.get(&raw_tid))
            .map(|(n, g)| (n.clone(), *g || tid_is_group))
            .unwrap_or_else(|| {
                let fallback = if tid_is_group {
                    format!("Nhóm {tid}")
                } else {
                    format!("Người dùng {tid}")
                };
                (fallback, tid_is_group)
            });
        let entry = threads
            .entry(tid.clone())
            .or_insert_with(|| (t_name.clone(), is_group, ts));
        if ts > entry.2 {
            entry.2 = ts;
        }

        let (text, mut meta) = decode_zalo_row_payload(&raw_msg, cipher_key, mtype);
        if let Some(q) = quote_opt {
            if !q.trim().is_empty() {
                meta.insert("quote".into(), serde_json::Value::String(q));
            }
        }
        let msg_type = map_zalo_pc_msg_type(mtype, &text, &meta);
        let final_msg_id = if !msg_id.is_empty() {
            msg_id
        } else if !cli_msg_id.is_empty() {
            cli_msg_id
        } else {
            format!("zalopc_{tid}_{ts}_{idx}")
        };
        let sender_name = if !dname.trim().is_empty() {
            dname
        } else if is_outgoing {
            "Tôi".to_string()
        } else {
            t_name
        };

        messages.push(StoredMessage {
            msg_id: final_msg_id,
            thread_id: tid,
            sender_id: from_uid,
            sender_name,
            text,
            msg_type: msg_type.to_string(),
            ts,
            is_outgoing,
            raw_json: if meta.is_empty() {
                String::new()
            } else {
                serde_json::Value::Object(meta).to_string()
            },
        });
    }

    (!messages.is_empty()).then(|| ParsedThreadBatch {
        label: label.to_string(),
        threads,
        messages,
    })
}

fn open_decrypted_sqlite_temp(
    db_path: &Path,
    cipher_key: &str,
    tag: &str,
) -> Option<(Connection, PathBuf)> {
    let raw = std::fs::read(db_path).ok()?;
    let wal = read_sibling_wal(db_path);
    let is_plaintext = raw.starts_with(SQLITE_MAGIC);
    let decrypted = if is_plaintext {
        raw
    } else {
        decrypt_sqlcipher_v4_with_wal(&raw, wal.as_deref(), cipher_key.as_bytes())?
    };
    let unique = format!(
        "ialo_zpc_{}_{}_{}.db",
        std::process::id(),
        tag,
        crate::param_cipher::random_hex(4)
    );
    let tmp_path = std::env::temp_dir().join(unique);
    std::fs::write(&tmp_path, &decrypted).ok()?;
    if is_plaintext {
        if let Some(wal_bytes) = wal {
            let mut wal_os = tmp_path.as_os_str().to_os_string();
            wal_os.push("-wal");
            let _ = std::fs::write(PathBuf::from(wal_os), wal_bytes);
        }
    }
    let conn = Connection::open(&tmp_path).ok()?;
    Some((conn, tmp_path))
}

fn cleanup_temp_sqlite(tmp_path: &Path) {
    let _ = std::fs::remove_file(tmp_path);
    for suffix in ["-wal", "-shm"] {
        let mut p = tmp_path.as_os_str().to_os_string();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
}

/// Check if an arbitrary plaintext SQLite file uses `i-alo` (`messages`) or Zalo PC (`message`) schema
/// and import all its rows cleanly into `dst_db_path`.
pub fn import_plaintext_or_pc_sqlite_file(
    file_path: &Path,
    dst_db_path: &str,
    extra_keys: &[String],
) -> Result<ImportReport> {
    let mut dst = MessageStore::open(dst_db_path)?;
    let mut report = ImportReport::default();
    let head = read_head_page(file_path)?;

    if head.starts_with(SQLITE_MAGIC) {
        let src_conn =
            Connection::open_with_flags(file_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let has_ialo_messages: bool = src_conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='messages'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            > 0;
        if has_ialo_messages {
            let src_store = MessageStore::open(file_path.to_string_lossy().as_ref())?;
            let src_threads = src_store.all_threads().unwrap_or_default();
            dst.conn.execute_batch("BEGIN")?;
            let step = (|| -> Result<(usize, usize)> {
                let mut t_cnt = 0usize;
                let mut m_cnt = 0usize;
                for st in &src_threads {
                    dst.upsert_thread(st)?;
                    t_cnt += 1;
                }
                let mut stmt = src_store.conn.prepare(
                    "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
                     FROM messages ORDER BY ts ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    let is_out: i64 = row.get(7).unwrap_or(0);
                    Ok(StoredMessage {
                        msg_id: row.get(0)?,
                        thread_id: row.get(1)?,
                        sender_id: row.get(2).unwrap_or_default(),
                        sender_name: row.get(3).unwrap_or_default(),
                        text: row.get(4).unwrap_or_default(),
                        msg_type: row.get(5).unwrap_or_default(),
                        ts: row.get(6).unwrap_or(0),
                        is_outgoing: is_out != 0,
                        raw_json: row.get(8).unwrap_or_default(),
                    })
                })?;
                for r in rows {
                    if dst.upsert_message(&r?)? {
                        m_cnt += 1;
                    }
                }
                Ok((t_cnt, m_cnt))
            })();
            match step {
                Ok((tc, mc)) => {
                    dst.conn.execute_batch("COMMIT")?;
                    report.threads_imported += tc;
                    report.messages_imported += mc;
                    report.sources_read.push(
                        file_path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into(),
                    );
                    return Ok(report);
                }
                Err(e) => {
                    let _ = dst.conn.execute_batch("ROLLBACK");
                    return Err(e);
                }
            }
        }

        let stem = file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let names = HashMap::new();
        let key_cand = extra_keys.first().map(String::as_str).unwrap_or_default();
        if let Some(batch) = parse_zalo_message_conn(
            &src_conn,
            stem,
            "",
            &names,
            key_cand,
            file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("sqlite"),
        ) {
            write_batch_to_store(&mut dst, &batch, &mut report)?;
            return Ok(report);
        }
        return Ok(report);
    }

    let accounts = scan_zalo_pc_path(file_path, extra_keys)?;
    if let Some(acct) = accounts.into_iter().next() {
        return import_zalo_pc_account_with_progress(
            &acct,
            dst_db_path,
            &AtomicBool::new(false),
            |_| {},
        );
    }
    Ok(report)
}

fn write_batch_to_store(
    dst: &mut MessageStore,
    batch: &ParsedThreadBatch,
    report: &mut ImportReport,
) -> Result<()> {
    dst.conn.execute_batch("BEGIN")?;
    let res = (|| -> Result<(usize, usize)> {
        let mut t_cnt = 0usize;
        let mut m_cnt = 0usize;
        for (tid, (name, is_group, last_ts)) in &batch.threads {
            dst.upsert_thread(&StoredThread {
                thread_id: tid.clone(),
                name: name.clone(),
                is_group: *is_group,
                last_ts: *last_ts,
                vanish_duration_sec: 0,
                vanish_started_at_sec: 0,
                last_read_msg_id: String::new(),
            })?;
            t_cnt += 1;
        }
        for sm in &batch.messages {
            if dst.upsert_message(sm)? {
                m_cnt += 1;
            }
        }
        Ok((t_cnt, m_cnt))
    })();
    match res {
        Ok((tc, mc)) => {
            dst.conn.execute_batch("COMMIT")?;
            report.threads_imported += tc;
            report.messages_imported += mc;
            report.sources_read.push(batch.label.clone());
            Ok(())
        }
        Err(e) => {
            let _ = dst.conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Decrypt and migrate every conversation database of one [`DiscoveredZaloAccount`] into `dst_db_path`.
/// Uses parallel worker threads to decrypt/parse `.db` + `.db-wal` files while committing through a single
/// SQLite writer connection and emitting progress snapshots.
pub fn import_zalo_pc_account_with_progress<F>(
    account: &DiscoveredZaloAccount,
    dst_db_path: &str,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<ImportReport>
where
    F: FnMut(ImportProgress),
{
    if account.encrypted && !account.key_available {
        anyhow::bail!(
            "Dữ liệu Zalo PC ({}) được mã hóa SQLCipher nhưng chưa khôi phục được khóa giải mã. Hãy mở Zalo PC hoặc đăng nhập đúng tài khoản này trong i-alo trước.",
            account.account_id
        );
    }

    let cipher_key = account.matched_key.as_deref().unwrap_or("");
    if let Some(ref single) = account.single_db_file {
        let report = import_plaintext_or_pc_sqlite_file(
            single,
            dst_db_path,
            &account.matched_key.iter().cloned().collect::<Vec<_>>(),
        )?;
        on_progress(ImportProgress {
            done_files: 1,
            total_files: 1,
            threads_imported: report.threads_imported,
            messages_imported: report.messages_imported,
            skipped_files: 0,
            current_label: account.account_id.clone(),
        });
        return Ok(report);
    }

    let mut id_to_name: HashMap<String, (String, bool)> = HashMap::new();
    if let Some(ref idx_path) = account.index_db {
        if let Some((conn, tmp_p)) = open_decrypted_sqlite_temp(idx_path, cipher_key, "idx") {
            let _ = query_names_from_index_db(&conn, &mut id_to_name);
            drop(conn);
            cleanup_temp_sqlite(&tmp_p);
        }
    }

    let mut db_files: Vec<PathBuf> = Vec::new();
    if let Some(ref msg_dir) = account.message_dir {
        if let Ok(entries) = std::fs::read_dir(msg_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let is_db = p.is_file()
                    && p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                        matches!(e.to_ascii_lowercase().as_str(), "db" | "sqlite" | "sqlite3")
                    });
                if is_db {
                    db_files.push(p);
                }
            }
        }
    }
    db_files.sort();
    let total_files = db_files.len();
    let mut dst = MessageStore::open(dst_db_path)?;
    let mut report = ImportReport::default();
    if total_files == 0 {
        return Ok(report);
    }

    let workers = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, 3))
        .unwrap_or(2);
    let next_idx = std::sync::atomic::AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel::<(String, Option<ParsedThreadBatch>)>();

    let mut done_files = 0usize;
    let mut skipped_files = 0usize;
    std::thread::scope(|scope| -> Result<()> {
        for w in 0..workers {
            let tx_w = tx.clone();
            let db_files_ref = &db_files;
            let next_ref = &next_idx;
            let names_ref = &id_to_name;
            let acct_id = account.account_id.as_str();
            scope.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                let Some(path) = db_files_ref.get(idx) else {
                    break;
                };
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_string();
                let batch = if let Some((conn, tmp_p)) =
                    open_decrypted_sqlite_temp(path, cipher_key, &format!("w{w}_{idx}"))
                {
                    let display = names_ref
                        .get(&stem)
                        .map(|(n, _)| n.clone())
                        .unwrap_or_else(|| stem.clone());
                    let label = format!("ZaloPC: {display} ({stem})");
                    let parsed = parse_zalo_message_conn(
                        &conn, &stem, acct_id, names_ref, cipher_key, &label,
                    );
                    drop(conn);
                    cleanup_temp_sqlite(&tmp_p);
                    parsed
                } else {
                    None
                };
                if tx_w.send((stem, batch)).is_err() {
                    break;
                }
            });
        }
        drop(tx);

        for (stem, batch_opt) in rx {
            done_files += 1;
            if let Some(batch) = batch_opt {
                write_batch_to_store(&mut dst, &batch, &mut report)?;
            } else {
                skipped_files += 1;
            }
            on_progress(ImportProgress {
                done_files,
                total_files,
                threads_imported: report.threads_imported,
                messages_imported: report.messages_imported,
                skipped_files,
                current_label: stem,
            });
        }
        Ok(())
    })?;

    Ok(report)
}
