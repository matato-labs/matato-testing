pub(super) fn png(mut bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return false;
    };
    bytes = rest;
    let mut header = false;
    let mut data = false;
    while bytes.len() >= 12 {
        let len = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        if len > bytes.len() - 12 {
            return false;
        }
        let content = &bytes[8..8 + len];
        match &bytes[4..8] {
            b"IHDR" if !header && len == 13 => {
                header = content[..8]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|dim| (1..=4096).contains(&u32::from_be_bytes(*dim)));
                if !header {
                    return false;
                }
            }
            b"IDAT" if header && len > 0 => data = true,
            b"IEND" => return header && data && len == 0 && bytes.len() == 12,
            b"PLTE" | b"tRNS" | b"sRGB" | b"gAMA" | b"cHRM" | b"pHYs" if header && !data => (),
            _ => return false,
        }
        bytes = &bytes[12 + len..];
    }
    false
}
