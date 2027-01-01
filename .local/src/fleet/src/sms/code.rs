//! The text side of agent-sms: the window a `--since` names, and the code a text holds.

use fleet_base::ere::Ere;

/// A number right after a keyword; there two 3-digit groups split by one space or hyphen are one code.
const KEYED: &str = "(^|[^a-z0-9])(code|pin|otp|passcode)s?([^a-z0-9][^0-9]{0,19})?([0-9]{4,8}|[0-9]{3}[ -][0-9]{3})([^0-9]|$)";
/// A 6-digit run, not part of a longer number.
const SIX: &str = "(^|[^0-9])[0-9]{6}([^0-9]|$)";
/// Any 4-8 digit run, not part of a longer number.
const RUN: &str = "(^|[^0-9])[0-9]{4,8}([^0-9]|$)";
/// A phone number: 3 digits and 4 joined by a hyphen, dot or space, after up to two more groups
/// ("555-1212", "1-800-555-1212", "800 555 1212"). The unkeyed runs read the text with it blanked.
const PHONE: &str = "(^|[^0-9])([0-9]{1,3}[-. ])?([0-9]{3}[-. ])?[0-9]{3}[-. ][0-9]{4}([^0-9]|$)";

/// Epoch milliseconds for "30s", "2m", "1h" before `now` (seconds), or an epoch-ms value (13
/// digits or more) as is; None for anything else.
pub fn since_ms(spec: &str, now: i64) -> Option<i64> {
    let (num, unit) = match spec.char_indices().last()? {
        (i, u @ ('s' | 'm' | 'h')) => (&spec[..i], Some(u)),
        _ => (spec, None),
    };
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = num.parse().ok()?;
    let secs = match unit {
        Some('s') => n,
        Some('m') => n.checked_mul(60)?,
        Some('h') => n.checked_mul(3600)?,
        _ => return (num.len() >= 13).then_some(n),
    };
    now.checked_sub(secs)?.checked_mul(1000)
}

/// The verification code in a text, or None: a keyed number first, then a 6-digit run, then any
/// 4-8 digit run, the last two read with phone numbers blanked, so a code-less text yields nothing.
pub fn first_code(text: &str) -> Option<String> {
    let blanked = Ere::new(PHONE).substitute(text, "\\1 \\4", true);
    let reads: [(&str, &str); 3] = [(KEYED, text), (SIX, &blanked), (RUN, &blanked)];
    let code = reads.into_iter().find_map(|(re, t)| {
        let g = Ere::icase(re).captures(t)?;
        let (a, b) = g.first().copied().flatten()?;
        Some(t.get(a..b)?.chars().filter(char::is_ascii_digit).collect())
    });
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(t: &str) -> Option<String> {
        first_code(t)
    }

    #[test]
    fn since_reads_units_and_epoch_ms() {
        assert_eq!(since_ms("30s", 1000), Some(970_000));
        assert_eq!(since_ms("2m", 1000), Some(880_000));
        assert_eq!(since_ms("1h", 4000), Some(400_000));
        assert_eq!(since_ms("1767000000000", 1), Some(1_767_000_000_000));
        for bad in ["", "soon", "123", "m", "1d", "-5m", "1.5h"] {
            assert_eq!(since_ms(bad, 1000), None, "{bad}");
        }
    }

    #[test]
    fn a_keyed_number_beats_a_year_and_a_six_digit_run_beats_both() {
        assert_eq!(
            code("(c) 2026 Acme. Your code is 12345").as_deref(),
            Some("12345")
        );
        assert_eq!(
            code("(c) 2026 Acme. Call 18005551212. Code: 734001").as_deref(),
            Some("734001")
        );
        assert_eq!(
            code("Shipping 2026 update. Verification code 4821").as_deref(),
            Some("4821")
        );
    }

    #[test]
    fn a_split_code_joins_only_after_a_keyword() {
        assert_eq!(
            code("Your Acme code is 123 456. Valid until 2026").as_deref(),
            Some("123456")
        );
        assert_eq!(
            code("Globex code is 654-321. Call 1-800-555-1212").as_deref(),
            Some("654321")
        );
        assert_eq!(
            code("Acme 4821. Call 1-800-555-1212").as_deref(),
            Some("4821")
        );
        assert_eq!(
            code("Globex ref 4821: call 800 555 1212 to verify").as_deref(),
            Some("4821")
        );
    }

    #[test]
    fn a_phone_number_alone_is_no_code() {
        assert_eq!(code("Acme: questions? Call 1-800-555-1212"), None);
        assert_eq!(code("Acme support 800 555 1212 or 800.555.1212"), None);
        assert_eq!(code("Acme: reply STOP to opt out"), None);
        assert_eq!(
            code("Globex login 735104 800-555-1212 or 12 Main St 4210").as_deref(),
            Some("735104")
        );
    }
}
