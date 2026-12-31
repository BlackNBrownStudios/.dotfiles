//! The read-only store credentials refresh probes with, read once from rbw before any probe, and
//! the signed tokens the store APIs take: store-auth.sh's rules (that file stays the home of the
//! bash readers'). A credential or token only ever reaches curl and openssl on stdin: never argv,
//! never a file on disk. Formats: docs/operations/release-state.md, "Store credentials".

use crate::release_state::tags;
use fleet_base::json::{self, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::process::{Command, Stdio};

pub const PLAY_API: &str = "https://androidpublisher.googleapis.com/androidpublisher/v3";
const PLAY_SCOPE: &str = "https://www.googleapis.com/auth/androidpublisher";
pub const ASC_API: &str = "https://api.appstoreconnect.apple.com/v1";
const GOOGLE_TOKEN: &str = "https://oauth2.googleapis.com/token";
/// The read-only app keys, one rbw entry per store, never the release keys the upload workflows use.
const RBW_PLAY: &str = "release_state_play";
const RBW_ASC: &str = "release_state_asc";
const RBW_STEAM: &str = "release_state_steam";
/// How long a signed token lives, in seconds: Google's assertion, Apple's JWT.
const GOOGLE_TTL: i64 = 600; // mechanism: Google's cap on an assertion is 3600
const ASC_TTL: i64 = 900; // mechanism: Apple's cap on a JWT is 1200

/// Each store's credential, or why there is none.
pub struct Creds {
    pub steam: Result<String, String>,
    pub play: Result<String, String>,
    pub asc: Result<String, String>,
}

/// What the store kinds named among the targets' `live` keys need. With no store kind rbw is never
/// touched; a locked vault is never unlocked here, since a bare `rbw get` on one raises pinentry
/// on the desktop.
pub fn load(kinds: &BTreeSet<String>) -> Creds {
    let none = || Err(String::new());
    let mut c = Creds {
        steam: none(),
        play: none(),
        asc: none(),
    };
    let has = |k: &str| kinds.contains(k);
    if !(has("steam") || has("play") || has("testflight")) {
        return c;
    }
    if let Err(why) = rbw_ready() {
        c.steam = Err(why.clone());
        if has("play") {
            c.play = Err(why.clone());
        }
        if has("testflight") {
            c.asc = Err(why);
        }
        return c;
    }
    if has("play") {
        c.play = google_token(RBW_PLAY, PLAY_SCOPE);
    }
    if has("testflight") {
        c.asc = asc_jwt(RBW_ASC);
    }
    if has("steam") {
        c.steam = match rbw_read(RBW_STEAM).1 {
            k if k.is_empty() => Err(format!("no rbw entry {RBW_STEAM}")),
            k => Ok(k),
        };
    }
    c
}

fn rbw_ready() -> Result<(), String> {
    if fleet_base::which("rbw").is_none() {
        return Err("rbw is not installed".into());
    }
    let mut c = tags::probe("rbw");
    c.arg("unlocked").stdout(Stdio::null());
    match fleet_base::status(&mut c) {
        Ok(s) if s.success() => Ok(()),
        _ => Err("rbw is locked".into()),
    }
}

/// `rbw get <entry>`: whether it answered, and its text less the last newlines.
fn rbw_read(entry: &str) -> (bool, String) {
    let mut c = tags::probe("rbw");
    c.args(["get", entry]);
    let (code, out) = fleet_base::code_and_out(&mut c);
    (code == 0, out.trim_end_matches('\n').to_string())
}

/// `.[k] // empty` of an entry's JSON.
fn secret_field(raw: &Value, k: &str) -> String {
    super::txt(raw.at(k))
}

/// The entry's JSON, or why it has none.
fn entry(name: &str) -> Result<Value, String> {
    match rbw_read(name) {
        (true, raw) if !raw.is_empty() => Ok(json::parse(&raw).unwrap_or(Value::Null)),
        _ => Err(format!("no rbw entry {name}")),
    }
}

/// A Play access token from a service-account entry.
fn google_token(name: &str, scope: &str) -> Result<String, String> {
    let raw = entry(name)?;
    let (email, pem) = (
        secret_field(&raw, "client_email"),
        secret_field(&raw, "private_key"),
    );
    if email.is_empty() || pem.is_empty() {
        return Err(format!("rbw entry {name} is not a service account"));
    }
    let now = fleet_base::clock::now();
    let claims = Value::obj(vec![
        ("iss", Value::Str(email)),
        ("scope", json::text(scope)),
        ("aud", json::text(GOOGLE_TOKEN)),
        ("iat", Value::Num(now as f64)),
        ("exp", Value::Num((now + GOOGLE_TTL) as f64)),
    ]);
    let header = r#"{"alg":"RS256","typ":"JWT"}"#;
    let assertion = jwt(false, header, &claims.to_json(), &pem)
        .ok_or_else(|| format!("cannot sign with rbw entry {name}"))?;
    let data =
        format!("grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer&assertion={assertion}");
    let answer = secret_curl(&[("url", GOOGLE_TOKEN), ("data", &data)])
        .ok_or("google token request failed")?;
    let token = json::parse(&answer)
        .map(|a| super::txt(a.at("access_token")))
        .unwrap_or_default();
    if token.is_empty() {
        return Err("google token answer has no token".into());
    }
    Ok(token)
}

/// An App Store Connect JWT from a {key_id, issuer_id, p8} entry, p8 the base64 of the PEM.
fn asc_jwt(name: &str) -> Result<String, String> {
    let raw = entry(name)?;
    let (kid, iss) = (
        secret_field(&raw, "key_id"),
        secret_field(&raw, "issuer_id"),
    );
    let pem = base64_decode(&secret_field(&raw, "p8"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if kid.is_empty() || iss.is_empty() || pem.is_empty() {
        return Err(format!("rbw entry {name} needs key_id, issuer_id and p8"));
    }
    let now = fleet_base::clock::now();
    let header = Value::obj(vec![
        ("alg", json::text("ES256")),
        ("kid", Value::Str(kid)),
        ("typ", json::text("JWT")),
    ]);
    let claims = Value::obj(vec![
        ("iss", Value::Str(iss)),
        ("iat", Value::Num(now as f64)),
        ("exp", Value::Num((now + ASC_TTL) as f64)),
        ("aud", json::text("appstoreconnect-v1")),
    ]);
    jwt(true, &header.to_json(), &claims.to_json(), &pem)
        .ok_or_else(|| format!("cannot sign with rbw entry {name}"))
}

/// A signed JWT (ES256 when `ec`, else RS256), None when openssl cannot sign with `pem`.
fn jwt(ec: bool, header: &str, claims: &str, pem: &str) -> Option<String> {
    let input = format!(
        "{}.{}",
        b64url(header.as_bytes()),
        b64url(claims.as_bytes())
    );
    let der = sign(&input, pem)?;
    let sig = if ec { jose_sig(&der)? } else { der };
    (!sig.is_empty()).then(|| format!("{input}.{}", b64url(&sig)))
}

/// `openssl dgst -sha256 -sign` of `input` with the key on openssl's stdin. The signing input is
/// no secret, so it goes in a file of its own, removed once signed.
fn sign(input: &str, pem: &str) -> Option<Vec<u8>> {
    let data = Scratch::new(input.as_bytes())?;
    let mut c = Command::new("openssl");
    c.args(["dgst", "-sha256", "-sign", "/dev/stdin", "-binary"])
        .arg(&data.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let out = feed(&mut c, pem)?;
    out.status.success().then_some(out.stdout)
}

/// A file holding non-secret bytes for one call, removed when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(bytes: &[u8]) -> Option<Scratch> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("release-state-jwt.{}.{n}", std::process::id()));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .ok()?;
        let s = Scratch(p);
        f.write_all(bytes).ok()?;
        Some(s)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Runs `c` with `input` on its stdin, written from a thread so a full pipe cannot stall it.
fn feed(c: &mut Command, input: &str) -> Option<std::process::Output> {
    let mut child = fleet_base::spawn(c).ok()?;
    let mut stdin = child.stdin.take()?;
    let input = input.to_string();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().ok();
    let _ = writer.join();
    out
}

/// A curl config of `key = "value"` lines; None when a value holds a quote, a backslash or a
/// control character, which would end its line early and let the rest read as another option.
fn curl_config(lines: &[(&str, &str)]) -> Option<String> {
    let safe = |v: &str| !v.chars().any(|c| c == '"' || c == '\\' || c.is_control());
    lines
        .iter()
        .map(|(k, v)| safe(v).then(|| format!("{k} = \"{v}\"\n")))
        .collect()
}

/// curl with its whole config (URL, header, body) on stdin, bounded like every probe; its body
/// when it answered 2xx. A value [`curl_config`] refuses makes no call.
fn secret_curl(lines: &[(&str, &str)]) -> Option<String> {
    let config = curl_config(lines)?;
    let mut c = tags::probe("curl");
    c.args(["-fsS", "-g", "--max-time", tags::PROBE_TIMEOUT, "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let out = feed(&mut c, &config)?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A GET of a store API, the bearer token (when one is given) in the config on curl's stdin.
pub fn store_get(url: &str, token: &str) -> Option<String> {
    let auth = format!("Authorization: Bearer {token}");
    let mut lines = vec![("url", url)];
    if !token.is_empty() {
        lines.push(("header", &auth));
    }
    secret_curl(&lines)
}

/// openssl signs ECDSA as DER (SEQUENCE of INTEGER r, INTEGER s); JOSE wants r and s as two
/// 32-byte integers. None for DER that is not that shape.
fn jose_sig(der: &[u8]) -> Option<Vec<u8>> {
    let (seq, rest) = tlv(der, 0x30)?;
    if !rest.is_empty() {
        return None;
    }
    let (r, rest) = tlv(seq, 0x02)?;
    let (s, rest) = tlv(rest, 0x02)?;
    if !rest.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(64);
    for n in [r, s] {
        let n = &n[n.iter().position(|b| *b != 0).unwrap_or(n.len())..];
        let n = &n[n.len().saturating_sub(32)..];
        out.extend(std::iter::repeat_n(0, 32 - n.len()));
        out.extend_from_slice(n);
    }
    Some(out)
}

/// One DER element of type `tag`: its content and what follows it.
fn tlv(b: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&t, b) = b.split_first()?;
    let (&l, b) = b.split_first()?;
    if t != tag {
        return None;
    }
    let (len, b) = if l < 0x80 {
        (l as usize, b)
    } else {
        let n = (l & 0x7f) as usize;
        if n == 0 || n > 2 || b.len() < n {
            return None;
        }
        (b[..n].iter().fold(0, |a, x| a << 8 | *x as usize), &b[n..])
    };
    (b.len() >= len).then(|| b.split_at(len))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// base64url with no padding, as JOSE writes each part.
fn b64url(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for chunk in b.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, x)| a | (*x as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            let c = B64[(n >> (18 - 6 * i) & 63) as usize];
            out.push(match c {
                b'+' => '-',
                b'/' => '_',
                c => c as char,
            });
        }
    }
    out
}

/// `base64 -d`: whitespace skipped, padding optional; None for any other byte off the alphabet.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        let v = B64.iter().position(|b| *b == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curl_config_value_that_could_end_its_line_makes_no_config() {
        assert_eq!(
            curl_config(&[
                ("url", "https://x/y?a=1"),
                ("header", "Authorization: Bearer t")
            ])
            .as_deref(),
            Some("url = \"https://x/y?a=1\"\nheader = \"Authorization: Bearer t\"\n")
        );
        for bad in ["t\"\noutput = \"/tmp/x", "a\\b", "a\rb"] {
            assert_eq!(curl_config(&[("header", bad)]), None, "{bad:?}");
        }
    }

    #[test]
    fn b64url_has_no_padding_and_the_url_alphabet() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn base64_decode_skips_whitespace_and_refuses_other_bytes() {
        assert_eq!(base64_decode("Zm9v\nYmFy").unwrap(), b"foobar");
        assert_eq!(base64_decode("Zg==").unwrap(), b"f");
        // NEGATIVE CONTROL: a byte off the alphabet is no base64
        assert!(base64_decode("Zm9v!").is_none());
    }

    #[test]
    fn jose_sig_pads_and_strips_each_integer_to_32_bytes() {
        // r with a leading zero (high bit set), s short.
        let mut r = vec![0u8];
        r.extend([0x80; 32]);
        let s = [0x01, 0x02];
        let mut der = vec![0x30, (2 + r.len() + 2 + s.len()) as u8, 0x02, r.len() as u8];
        der.extend(&r);
        der.extend([0x02, s.len() as u8]);
        der.extend(s);
        let raw = jose_sig(&der).unwrap();
        assert_eq!(raw.len(), 64);
        assert_eq!(&raw[..32], &[0x80; 32]);
        assert_eq!(&raw[62..], &[0x01, 0x02]);
        assert!(raw[32..62].iter().all(|b| *b == 0));
        // NEGATIVE CONTROL: not a SEQUENCE
        assert!(jose_sig(&[0x02, 0x01, 0x00]).is_none());
    }
}
