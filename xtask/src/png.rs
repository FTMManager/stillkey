//! Writes a screenshot as a PNG file (docs/12 section 6): eight bits a
//! channel, red, green and blue, not interlaced. The pixel data goes into
//! deflate blocks of the stored kind, so there is no compression and no
//! library: the file is as large as the picture, and every viewer reads it.

/// The eight bytes every PNG file starts with.
const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
/// The most bytes one stored block holds.
const BLOCK_MAX: usize = 65_535;

const CRC_TABLE: [u32; 256] = crc_table();

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            bit += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

/// The CRC-32 of a chunk's type and data.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| CRC_TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8))
}

/// The Adler-32 of the data in a zlib stream.
fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 bytes are the most whose sums stay below 2^32 without a division.
    for part in bytes.chunks(5552) {
        for &byte in part {
            a += u32::from(byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// The file for a picture of `width` by `height` pixels, three bytes a
/// pixel, red first, row after row from the top.
pub fn encode(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, String> {
    let row = width as usize * 3;
    if width == 0 || height == 0 || rgb.len() != row * height as usize {
        return Err(format!("a picture of {width}x{height} does not have {} bytes", rgb.len()));
    }
    // Every row with the byte in front that says "no filter".
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgb.chunks_exact(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    // A zlib stream: its header, the stored blocks, the checksum.
    let mut stream = vec![0x78, 0x01];
    let last = raw.len().div_ceil(BLOCK_MAX) - 1;
    for (index, block) in raw.chunks(BLOCK_MAX).enumerate() {
        let len = block.len() as u16;
        stream.push(u8::from(index == last));
        stream.extend_from_slice(&len.to_le_bytes());
        stream.extend_from_slice(&(!len).to_le_bytes());
        stream.extend_from_slice(block);
    }
    stream.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    // Eight bits a channel; colour type 2, RGB; deflate; the one filter
    // method; not interlaced.
    header.extend_from_slice(&[8, 2, 0, 0, 0]);

    let mut out = Vec::with_capacity(stream.len() + 64);
    out.extend_from_slice(&SIGNATURE);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &stream);
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chunks of a file: type and data, after a check of each CRC.
    fn chunks(file: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        assert_eq!(file[..8], SIGNATURE);
        let mut rest = &file[8..];
        let mut all = Vec::new();
        while !rest.is_empty() {
            let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            let kind: [u8; 4] = rest[4..8].try_into().unwrap();
            let data = rest[8..8 + len].to_vec();
            let crc = u32::from_be_bytes(rest[8 + len..12 + len].try_into().unwrap());
            assert_eq!(crc, crc32(&rest[4..8 + len]), "the CRC of {}", String::from_utf8_lossy(&kind));
            all.push((kind, data));
            rest = &rest[12 + len..];
        }
        all
    }

    /// What a zlib stream of stored blocks holds.
    fn stored(stream: &[u8]) -> Vec<u8> {
        assert_eq!(stream[..2], [0x78, 0x01]);
        // The two header bytes are a multiple of 31, as zlib asks.
        assert_eq!(u16::from_be_bytes([stream[0], stream[1]]) % 31, 0);
        let mut rest = &stream[2..];
        let mut data = Vec::new();
        loop {
            let last = rest[0];
            assert!(last <= 1, "a block that is not of the stored kind");
            let len = u16::from_le_bytes([rest[1], rest[2]]);
            assert_eq!(u16::from_le_bytes([rest[3], rest[4]]), !len);
            data.extend_from_slice(&rest[5..5 + len as usize]);
            rest = &rest[5 + len as usize..];
            if last == 1 {
                break;
            }
        }
        assert_eq!(rest, adler32(&data).to_be_bytes());
        data
    }

    #[test]
    fn the_checksums_are_the_published_ones() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(b""), 1);
        // Longer than one run of sums without a division.
        let long = vec![0xFFu8; 20_000];
        let (mut a, mut b) = (1u64, 0u64);
        for &byte in &long {
            a = (a + u64::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        assert_eq!(u64::from(adler32(&long)), b << 16 | a);
    }

    #[test]
    fn one_pixel_is_this_file_byte_for_byte() {
        let file = encode(1, 1, &[0x3D, 0xDC, 0xFF]).unwrap();
        let mut want = SIGNATURE.to_vec();
        want.extend_from_slice(&[0, 0, 0, 13]);
        want.extend_from_slice(b"IHDR");
        want.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
        want.extend_from_slice(&[0x90, 0x77, 0x53, 0xDE]);
        let raw = [0, 0x3D, 0xDC, 0xFF];
        let mut stream = vec![0x78, 0x01, 0x01, 0x04, 0x00, 0xFB, 0xFF];
        stream.extend_from_slice(&raw);
        stream.extend_from_slice(&adler32(&raw).to_be_bytes());
        want.extend_from_slice(&(stream.len() as u32).to_be_bytes());
        let mut idat = b"IDAT".to_vec();
        idat.extend_from_slice(&stream);
        want.extend_from_slice(&idat);
        want.extend_from_slice(&crc32(&idat).to_be_bytes());
        want.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
        assert_eq!(file, want);
    }

    #[test]
    fn a_picture_comes_back_row_by_row_from_its_file() {
        // 200 by 150 pixels are more than one stored block holds.
        let (width, height) = (200u32, 150u32);
        let rgb: Vec<u8> = (0..width * height * 3).map(|i| (i * 7 % 251) as u8).collect();
        let file = encode(width, height, &rgb).unwrap();
        let all = chunks(&file);
        let kinds: Vec<&[u8; 4]> = all.iter().map(|(kind, _)| kind).collect();
        assert_eq!(kinds, [b"IHDR", b"IDAT", b"IEND"]);
        assert_eq!(all[0].1, [0, 0, 0, 200, 0, 0, 0, 150, 8, 2, 0, 0, 0]);
        assert!(all[2].1.is_empty());

        let raw = stored(&all[1].1);
        let row = width as usize * 3;
        assert_eq!(raw.len(), (row + 1) * height as usize);
        assert!(raw.len() > BLOCK_MAX);
        for (line, want) in raw.chunks_exact(row + 1).zip(rgb.chunks_exact(row)) {
            assert_eq!(line[0], 0, "a row with a filter");
            assert_eq!(&line[1..], want);
        }
    }

    #[test]
    fn a_block_that_is_exactly_full_is_the_last_one() {
        // 771 rows of 28 pixels are 771 times 85 bytes: 65 535, one block.
        let file = encode(28, 771, &vec![9u8; 28 * 771 * 3]).unwrap();
        let stream = &chunks(&file)[1].1;
        assert_eq!((stream[2], stored(stream).len()), (1, BLOCK_MAX));
        // The block, its five bytes in front, and the stream's six around.
        assert_eq!(stream.len(), 2 + 5 + BLOCK_MAX + 4);
        // One row of 21 845 pixels is one byte more: a second block.
        let file = encode(21_845, 1, &vec![9u8; 3 * 21_845]).unwrap();
        let stream = &chunks(&file)[1].1;
        assert_eq!((stream[2], stored(stream).len()), (0, BLOCK_MAX + 1));
        assert_eq!(stream.len(), 2 + 5 + BLOCK_MAX + 5 + 1 + 4);
    }

    #[test]
    fn a_picture_with_the_wrong_number_of_bytes_is_refused() {
        assert!(encode(2, 2, &[0; 11]).is_err());
        assert!(encode(2, 2, &[0; 13]).is_err());
        assert!(encode(0, 2, &[]).is_err());
        assert!(encode(2, 0, &[]).is_err());
        assert!(encode(2, 2, &[0; 12]).is_ok());
    }
}
