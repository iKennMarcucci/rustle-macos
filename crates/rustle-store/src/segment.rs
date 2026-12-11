#![allow(unsafe_code)]

use std::ffi::{c_int, c_void};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr;

pub const ROTATE_AT: u64 = 1024 * 1024;
pub const FILE_HEADER: &[u8; 5] = b"RSSG\x01";
const FRAME_HEADER: usize = 13;
const CODEC_RAW: u8 = 0;
const CODEC_LZFSE: u8 = 1;
const COMPRESSION_LZFSE: c_int = 0x801;
const MIN_COMPRESSED: usize = 64;
const PREFIX: &str = "seg-";
const SUFFIX: &str = ".bin";
const CRC_TABLE: [u32; 256] = crc_table();

#[link(name = "compression")]
unsafe extern "C" {
    fn compression_encode_buffer(
        destination: *mut u8,
        destination_size: usize,
        source: *const u8,
        source_size: usize,
        scratch: *mut c_void,
        algorithm: c_int,
    ) -> usize;
    fn compression_decode_buffer(
        destination: *mut u8,
        destination_size: usize,
        source: *const u8,
        source_size: usize,
        scratch: *mut c_void,
        algorithm: c_int,
    ) -> usize;
}

/// Builds the CRC-32 (IEEE) lookup table.
///
/// # Returns
/// The 256 entries.
const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 {
                0xEDB8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

/// Computes the CRC-32 (IEEE) of some bytes.
///
/// # Arguments
/// * `bytes` - The data.
///
/// # Returns
/// The checksum.
pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, byte| {
        CRC_TABLE[usize::from((crc as u8) ^ byte)] ^ (crc >> 8)
    })
}

/// Compresses bytes with Apple's LZFSE.
///
/// # Arguments
/// * `raw` - The data.
///
/// # Returns
/// The compressed bytes, or `None` when they would not be smaller.
pub fn lzfse_encode(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < MIN_COMPRESSED {
        return None;
    }
    let mut out = vec![0u8; raw.len()];
    let written = unsafe {
        compression_encode_buffer(
            out.as_mut_ptr(),
            out.len(),
            raw.as_ptr(),
            raw.len(),
            ptr::null_mut(),
            COMPRESSION_LZFSE,
        )
    };
    if written == 0 || written >= raw.len() {
        return None;
    }
    out.truncate(written);
    Some(out)
}

/// Decompresses LZFSE data of a known size.
///
/// # Arguments
/// * `data` - The compressed bytes.
/// * `raw_len` - The size before compression.
///
/// # Returns
/// The original bytes, or `None` when the data does not decode to exactly that size.
pub fn lzfse_decode(data: &[u8], raw_len: usize) -> Option<Vec<u8>> {
    let mut out = vec![0u8; raw_len.checked_add(1)?];
    let written = unsafe {
        compression_decode_buffer(
            out.as_mut_ptr(),
            out.len(),
            data.as_ptr(),
            data.len(),
            ptr::null_mut(),
            COMPRESSION_LZFSE,
        )
    };
    if written != raw_len {
        return None;
    }
    out.truncate(raw_len);
    Some(out)
}

/// Builds a frame: length, checksum, codec, original length and payload.
///
/// # Arguments
/// * `raw` - The encoded block.
///
/// # Returns
/// The frame, LZFSE-compressed when that is smaller.
pub fn encode_frame(raw: &[u8]) -> Vec<u8> {
    let (codec, payload) = match lzfse_encode(raw) {
        Some(compressed) => (CODEC_LZFSE, compressed),
        None => (CODEC_RAW, raw.to_vec()),
    };
    let mut body = Vec::with_capacity(5 + payload.len());
    body.push(codec);
    body.extend_from_slice(&u32::try_from(raw.len()).unwrap_or(u32::MAX).to_le_bytes());
    body.extend_from_slice(&payload);
    let mut frame = Vec::with_capacity(FRAME_HEADER + payload.len());
    frame.extend_from_slice(
        &u32::try_from(payload.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    frame.extend_from_slice(&crc32(&body).to_le_bytes());
    frame.extend_from_slice(&body);
    frame
}

/// Checks a frame and returns the encoded block in it.
///
/// # Arguments
/// * `frame` - One whole frame.
///
/// # Returns
/// The original bytes, or `None` when the frame is torn, damaged or uses an unknown codec.
pub fn decode_frame(frame: &[u8]) -> Option<Vec<u8>> {
    let length = usize::try_from(u32::from_le_bytes(frame.get(0..4)?.try_into().ok()?)).ok()?;
    let crc = u32::from_le_bytes(frame.get(4..8)?.try_into().ok()?);
    let body = frame.get(8..)?;
    if body.len() != length + 5 || crc32(body) != crc {
        return None;
    }
    let raw_len = usize::try_from(u32::from_le_bytes(body.get(1..5)?.try_into().ok()?)).ok()?;
    let payload = &body[5..];
    match body[0] {
        CODEC_RAW if payload.len() == raw_len => Some(payload.to_vec()),
        CODEC_LZFSE => lzfse_decode(payload, raw_len),
        _ => None,
    }
}

/// Names a segment file.
///
/// # Arguments
/// * `number` - The segment number.
///
/// # Returns
/// `seg-NNNNNN.bin`.
pub fn segment_name(number: u32) -> String {
    format!("{PREFIX}{number:06}{SUFFIX}")
}

/// Reads the number from a segment file name.
///
/// # Arguments
/// * `name` - A file name.
///
/// # Returns
/// The number, or `None` for other names.
pub fn segment_number(name: &str) -> Option<u32> {
    let digits = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    if digits.len() < 6 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Appends a frame to a segment file, creating it owner-only with its header first.
///
/// # Arguments
/// * `path` - The segment file.
/// * `frame` - The frame.
///
/// # Returns
/// The frame's offset and the bytes added to the file.
///
/// # Errors
/// Returns the I/O error.
pub fn append_frame(path: &Path, frame: &[u8]) -> io::Result<(u64, u64)> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    let mut offset = file.metadata()?.len();
    let mut added = 0;
    if offset == 0 {
        file.write_all(FILE_HEADER)?;
        offset = FILE_HEADER.len() as u64;
        added = offset;
    }
    file.write_all(frame)?;
    Ok((offset, added + frame.len() as u64))
}

/// Reads and checks one frame of a segment file.
///
/// # Arguments
/// * `path` - The segment file.
/// * `offset` - Where the frame starts.
/// * `length` - The frame's size.
///
/// # Returns
/// The encoded block, or `None` when the file is missing, short or damaged there.
pub fn read_frame(path: &Path, offset: u64, length: u64) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    let mut header = [0u8; FILE_HEADER.len()];
    file.read_exact(&mut header).ok()?;
    if &header != FILE_HEADER {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut frame = vec![0u8; usize::try_from(length).ok()?];
    file.read_exact(&mut frame).ok()?;
    decode_frame(&frame)
}
