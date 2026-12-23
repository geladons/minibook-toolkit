//! Language-independent fragments of `powercfg` output parsing.
//!
//! powercfg localizes labels and friendly names. Machine logic therefore keys
//! on stable structure instead: GUID shape and the scalar hexadecimal value
//! lines emitted by targeted `/qh` queries. The two current values are printed
//! in AC-then-DC order after any possible-value rows; taking the final two
//! scalar hex values preserves that contract even if a future build renders
//! possible indexes in hexadecimal too.

/// Extract the first canonical GUID-shaped ASCII sequence in `text`.
/// Shape validation is deliberately local and dependency-free; this is output
/// parsing, not UUID semantics.
pub fn extract_guid(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() < 36 {
        return None;
    }
    for start in 0..=bytes.len() - 36 {
        let candidate = &bytes[start..start + 36];
        if candidate[8] != b'-'
            || candidate[13] != b'-'
            || candidate[18] != b'-'
            || candidate[23] != b'-'
        {
            continue;
        }
        if candidate
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
        {
            return std::str::from_utf8(candidate).ok();
        }
    }
    None
}

fn hex_scalar_after_colon(line: &str) -> Option<u32> {
    let (_, value) = line.split_once(':')?;
    let value = value.trim();
    let digits = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))?;
    if digits.len() != 8 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// Parse AC/DC power-setting indices from a targeted `powercfg /qh` report
/// without matching localized `Current AC/DC Power Setting Index` labels.
/// Returns None unless at least two exact scalar hex values exist; the final
/// two are the current AC and current DC rows in powercfg's stable ordering.
pub fn parse_setting_indices(text: &str) -> Option<(u32, u32)> {
    let values: Vec<u32> = text.lines().filter_map(hex_scalar_after_colon).collect();
    if values.len() < 2 {
        return None;
    }
    Some((values[values.len() - 2], values[values.len() - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_shape_is_extracted_and_bad_hex_rejected() {
        assert_eq!(
            extract_guid("x DC9C4BA4-DDAE-4F9C-B6E4-FD78293D3B15 y"),
            Some("DC9C4BA4-DDAE-4F9C-B6E4-FD78293D3B15")
        );
        assert!(extract_guid("zzzzzzzz-f694-41f0-9685-ff5bb260df2e").is_none());
    }

    #[test]
    fn indices_do_not_depend_on_english_current_labels() {
        let localized = " localized ac row: 0x00000001\r\n localized dc row: 0x00000000\r\n";
        assert_eq!(parse_setting_indices(localized), Some((1, 0)));
    }

    #[test]
    fn possible_index_rows_are_ignored_and_current_rows_win() {
        let text = "Possible Setting Index: 000\r\n\
                    Possible Setting Index: 001\r\n\
                    Current AC Power Setting Index: 0x00000001\r\n\
                    Current DC Power Setting Index: 0x00000002\r\n";
        assert_eq!(parse_setting_indices(text), Some((1, 2)));

        // Defensive forward compatibility: even if possible rows become hex,
        // the final two rows remain the current AC/DC pair.
        let future = "Possible Setting Index: 0x00000000\r\n\
                      Possible Setting Index: 0x00000001\r\n\
                      anything ac: 0x00000001\r\n\
                      anything dc: 0x00000000\r\n";
        assert_eq!(parse_setting_indices(future), Some((1, 0)));
    }

    #[test]
    fn missing_or_malformed_indices_are_rejected() {
        assert_eq!(parse_setting_indices("nothing relevant"), None);
        assert_eq!(parse_setting_indices("ac: 0x00000001"), None);
        assert_eq!(
            parse_setting_indices("ac: 0x00000001\ndc: not-hex"),
            None
        );
    }
}
