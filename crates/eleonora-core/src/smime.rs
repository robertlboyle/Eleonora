//! S/MIME: signing and encrypting the mail you send, reading signed and encrypted mail you
//! get.
//!
//! - **Your certificate** comes from a .pfx / .p12 file (what Windows, the Mac's Keychain, and
//!   certificate authorities export) or PEM files: the private key goes into this computer's
//!   credential store (`smime:<address>`, PKCS #8), the certificate and its chain into the setting
//!   `smime-own` (public; synced, so other computers know you have one, but each needs the key
//!   imported to sign or decrypt there).
//! - **Other people's certificates** are collected from the signed mail they send (`smime-certs`,
//!   by address), as Outlook and Thunderbird do: you can encrypt to someone once they've sent you
//!   a signed message.
//! - **Sending** (`protect`): signed = multipart/signed with a detached CMS SignedData (SHA-256,
//!   RSA PKCS #1 v1.5); encrypted = application/pkcs7-mime EnvelopedData (AES-256-CBC, the key
//!   for each recipient and for you, so your Sent copy can be read). Signed and encrypted = signed
//!   first, then encrypted (RFC 8551's usual order).
//! - **Reading** (`open`): done each time a message is shown; the stored bytes never change, so a
//!   key imported later opens mail that came before it.
//!
//! RSA certificates only for now (nearly every S/MIME certificate). A signature is checked
//! against the certificate in it, the sender's address, and the certificate's dates; whether a
//! certificate authority vouches for it isn't checked yet (said so in the window and the manual).

use crate::error::{Error, Result};
use base64::Engine as _;
use cms::builder::{
    ContentEncryptionAlgorithm, EnvelopedDataBuilder, KeyEncryptionInfo, KeyTransRecipientInfoBuilder, SignedDataBuilder, SignerInfoBuilder,
    create_signing_time_attribute,
};
use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::ContentInfo;
use cms::enveloped_data::{EnvelopedData, RecipientIdentifier, RecipientInfo};
use cms::signed_data::{EncapsulatedContentInfo, SignedData, SignerIdentifier};
use der::asn1::{ObjectIdentifier, OctetString};
use der::{Any, Decode, Encode};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use x509_cert::Certificate;
use x509_cert::spki::AlgorithmIdentifierOwned;

const ID_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
const ID_SIGNED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
const ID_ENVELOPED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.3");
const ID_ENCRYPTED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.6");
const ID_AUTH_ENVELOPED: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.1.23");
const ID_MESSAGE_DIGEST: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
const ID_SHA1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.14.3.2.26");
const ID_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const ID_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.2");
const ID_SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.3");
const RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const RSAES_OAEP: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.7");
const RSASSA_PSS: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.10");
const AES128_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.2");
const AES192_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.22");
const AES256_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.42");
const DES_EDE3_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.3.7");
const PBES2: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.5.13");
const PBE_SHA1_3DES: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.12.1.3");
const PBE_SHA1_RC2_40: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.12.1.6");
const KEY_BAG: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.12.10.1.1");
const SHROUDED_KEY_BAG: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.12.10.1.2");
const CERT_BAG: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.12.10.1.3");

/// Settings: your certificates (by address) and the ones collected from others' signed mail.
pub const OWN_SETTING: &str = "smime-own";
pub const CERTS_SETTING: &str = "smime-certs";
/// What a new message starts with: {sign, encrypt} (both off until chosen).
pub const DEFAULTS_SETTING: &str = "smime";

fn b64() -> &'static base64::engine::GeneralPurpose {
    &base64::engine::general_purpose::STANDARD
}

fn bad(what: impl std::fmt::Display) -> Error {
    Error::Other(what.to_string())
}

// ------------------------------------------------------------------ certificates

/// What the window shows about a certificate.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CertInfo {
    /// The addresses it's for (its subject alternative names, else the subject's emailAddress).
    pub addresses: Vec<String>,
    pub name: String,
    pub issuer: String,
    /// Unix seconds.
    pub not_before: i64,
    pub not_after: i64,
    /// SHA-256 of the certificate, in hexadecimal.
    pub fingerprint: String,
    /// Made by the person themself (issuer = subject): fine between people who trust each other.
    pub self_signed: bool,
}

pub fn read_cert(der_bytes: &[u8]) -> Result<Certificate> {
    Certificate::from_der(der_bytes).map_err(|e| bad(format!("that isn't a certificate Eleonora can read ({e})")))
}

pub fn cert_info(der_bytes: &[u8]) -> Result<CertInfo> {
    let cert = read_cert(der_bytes)?;
    let tbs = cert.tbs_certificate();
    let mut addresses: Vec<String> = Vec::new();
    if let Ok(Some((_, san))) = tbs.get_extension::<x509_cert::ext::pkix::SubjectAltName>() {
        for name in san.0.iter() {
            if let x509_cert::ext::pkix::name::GeneralName::Rfc822Name(a) = name {
                addresses.push(a.to_string().trim().to_lowercase());
            }
        }
    }
    if addresses.is_empty() {
        if let Ok(Some(a)) = tbs.subject().email_address() {
            addresses.push(a.to_string().trim().to_lowercase());
        }
    }
    addresses.dedup();
    let name = match tbs.subject().common_name() {
        Ok(Some(cn)) => cn.value().into_owned(),
        _ => tbs.subject().to_string(),
    };
    let issuer = match tbs.issuer().common_name() {
        Ok(Some(cn)) => cn.value().into_owned(),
        _ => tbs.issuer().to_string(),
    };
    let secs = |t: &x509_cert::time::Time| t.to_unix_duration().as_secs() as i64;
    Ok(CertInfo {
        addresses,
        name,
        issuer,
        not_before: secs(&tbs.validity().not_before),
        not_after: secs(&tbs.validity().not_after),
        fingerprint: hex(&sha2::Sha256::digest(der_bytes)),
        self_signed: tbs.issuer() == tbs.subject(),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn public_key(cert: &Certificate) -> Result<rsa::PublicKey> {
    let spki = cert.tbs_certificate().subject_public_key_info().to_der().map_err(bad)?;
    rsa::PublicKey::from_public_key_der(&spki).map_err(|_| bad("only RSA certificates can be used with Eleonora's S/MIME for now"))
}

fn issuer_serial(cert: &Certificate) -> IssuerAndSerialNumber {
    IssuerAndSerialNumber { issuer: cert.tbs_certificate().issuer().clone(), serial_number: cert.tbs_certificate().serial_number().clone() }
}

/// Your certificate as imported: the private key (PKCS #8 DER), your certificate, and the ones
/// above it (sent along with signed mail so others can follow it up).
pub struct Identity {
    pub key: Vec<u8>,
    pub cert: Vec<u8>,
    pub chain: Vec<Vec<u8>>,
}

/// Reads a .pfx / .p12 file or PEM text (a certificate and a private key, the key plain or
/// encrypted with `password`). The certificate kept is the one the key belongs to.
pub fn import(bytes: &[u8], password: &str) -> Result<Identity> {
    let (keys, certs) = if bytes.windows(11).any(|w| w == b"-----BEGIN ") { read_pem(bytes, password)? } else { read_pfx(bytes, password)? };
    if keys.is_empty() {
        return Err(bad("there's no private key in it: export your certificate with its private key (a .pfx or .p12 file)"));
    }
    for key in &keys {
        let private = rsa::PrivateKey::from_pkcs8_der(key).map_err(|_| bad("its private key isn't an RSA key: only RSA can be used for now"))?;
        let public = private.to_public_key();
        if let Some(i) = certs.iter().position(|c| read_cert(c).ok().and_then(|c| public_key(&c).ok()).is_some_and(|p| p == public)) {
            let chain = certs.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, c)| c.clone()).collect();
            return Ok(Identity { key: key.clone(), cert: certs[i].clone(), chain });
        }
    }
    Err(bad(if certs.is_empty() { "there's no certificate in it" } else { "none of its certificates belongs to its private key" }))
}

fn read_pem(bytes: &[u8], password: &str) -> Result<(Vec<Vec<u8>>, Vec<Vec<u8>>)> {
    let text = String::from_utf8_lossy(bytes);
    let (mut keys, mut certs) = (Vec::new(), Vec::new());
    let mut rest: &str = &text;
    while let Some(start) = rest.find("-----BEGIN ") {
        let block = &rest[start..];
        let Some(label_end) = block[11..].find("-----") else { break };
        let label = &block[11..11 + label_end];
        let end_marker = format!("-----END {label}-----");
        let Some(end) = block.find(&end_marker) else { break };
        let whole = &block[..end + end_marker.len()];
        rest = &block[end + end_marker.len()..];
        let (_, der_bytes) = der::pem::decode_vec(whole.as_bytes()).map_err(|e| bad(format!("a PEM block couldn't be read ({e})")))?;
        match label {
            "CERTIFICATE" => certs.push(der_bytes),
            "PRIVATE KEY" => keys.push(der_bytes),
            "RSA PRIVATE KEY" => {
                use rsa::pkcs1::DecodeRsaPrivateKey;
                let k = rsa::PrivateKey::from_pkcs1_der(&der_bytes).map_err(|_| bad("its RSA private key couldn't be read"))?;
                keys.push(k.to_pkcs8_der().map_err(bad)?.as_bytes().to_vec());
            }
            "ENCRYPTED PRIVATE KEY" => keys.push(decrypt_private_key(&der_bytes, password)?),
            _ => {}
        }
    }
    Ok((keys, certs))
}

fn read_pfx(bytes: &[u8], password: &str) -> Result<(Vec<Vec<u8>>, Vec<Vec<u8>>)> {
    use pkcs12::pfx::Pfx;
    let pfx = Pfx::from_der(bytes).map_err(|_| bad("that isn't a certificate file Eleonora can read (a .pfx, .p12, or PEM file)"))?;
    if pfx.auth_safe.content_type != ID_DATA {
        return Err(bad("this certificate file is protected by a public key, not a password: Eleonora can't open it"));
    }
    let safes = OctetString::from_der(&pfx.auth_safe.content.to_der().map_err(bad)?).map_err(bad)?;
    let safes: Vec<ContentInfo> = Vec::<ContentInfo>::from_der(safes.as_bytes()).map_err(bad)?;
    let (mut keys, mut certs) = (Vec::new(), Vec::new());
    for safe in safes {
        let contents = if safe.content_type == ID_DATA {
            OctetString::from_der(&safe.content.to_der().map_err(bad)?).map_err(bad)?.as_bytes().to_vec()
        } else if safe.content_type == ID_ENCRYPTED_DATA {
            let enc = cms::encrypted_data::EncryptedData::from_der(&safe.content.to_der().map_err(bad)?).map_err(bad)?;
            let info = enc.enc_content_info;
            let ct = info.encrypted_content.ok_or_else(|| bad("an encrypted part of the file is empty"))?;
            pbe_decrypt(&info.content_enc_alg, ct.as_bytes(), password)?
        } else {
            continue;
        };
        let bags = pkcs12::safe_bag::SafeContents::from_der(&contents).map_err(bad)?;
        for bag in bags {
            // bag values are [0] EXPLICIT: the inner value follows that tag's header
            let inner = der::asn1::AnyRef::from_der(&bag.bag_value).map_err(bad)?.value().to_vec();
            if bag.bag_id == CERT_BAG {
                let cb = pkcs12::CertBag::from_der(&inner).map_err(bad)?;
                certs.push(cb.cert_value.as_bytes().to_vec());
            } else if bag.bag_id == SHROUDED_KEY_BAG {
                keys.push(decrypt_private_key(&inner, password)?);
            } else if bag.bag_id == KEY_BAG {
                keys.push(inner);
            }
        }
    }
    Ok((keys, certs))
}

/// An EncryptedPrivateKeyInfo, opened with the password.
fn decrypt_private_key(der_bytes: &[u8], password: &str) -> Result<Vec<u8>> {
    let info = pkcs12::pbe_params::EncryptedPrivateKeyInfo::from_der(der_bytes).map_err(bad)?;
    pbe_decrypt(&info.encryption_algorithm, info.encrypted_data.as_bytes(), password)
}

/// Password-based decryption: PBES2 (AES or 3DES, what current Windows / OpenSSL export) or
/// PKCS #12's own SHA-1 with 3DES (older exports). RC2-40 (very old exports) isn't read.
fn pbe_decrypt(alg: &AlgorithmIdentifierOwned, ct: &[u8], password: &str) -> Result<Vec<u8>> {
    let wrong = || bad("the password is wrong, or the file is damaged");
    if alg.oid == PBES2 {
        let params = alg.parameters.as_ref().ok_or_else(wrong)?.to_der().map_err(bad)?;
        let params = pkcs8::pkcs5::pbes2::Parameters::from_der(&params).map_err(bad)?;
        let scheme = pkcs8::pkcs5::EncryptionScheme::from(params);
        let mut buf = ct.to_vec();
        let plain = scheme.decrypt_in_place(password, &mut buf).map_err(|_| wrong())?;
        return Ok(plain.to_vec());
    }
    if alg.oid == PBE_SHA1_3DES {
        let params = alg.parameters.as_ref().ok_or_else(wrong)?.to_der().map_err(bad)?;
        let params = pkcs12::pbe_params::Pkcs12PbeParams::from_der(&params).map_err(bad)?;
        use pkcs12::kdf::{Pkcs12KeyType, derive_key_utf8};
        let salt = params.salt.as_bytes();
        let key = derive_key_utf8::<sha1::Sha1>(password, salt, Pkcs12KeyType::EncryptionKey, params.iterations, 24).map_err(bad)?;
        let iv = derive_key_utf8::<sha1::Sha1>(password, salt, Pkcs12KeyType::Iv, params.iterations, 8).map_err(bad)?;
        return cbc_decrypt(DES_EDE3_CBC, &key, &iv, ct).map_err(|_| wrong());
    }
    if alg.oid == PBE_SHA1_RC2_40 {
        return Err(bad("this certificate file uses RC2, an old encryption Eleonora doesn't read: export it again from Windows' certificate manager (or `openssl pkcs12`) with AES"));
    }
    Err(bad(format!("this certificate file is protected in a way Eleonora doesn't read ({})", alg.oid)))
}

fn cbc_decrypt(alg: ObjectIdentifier, key: &[u8], iv: &[u8], ct: &[u8]) -> Result<Vec<u8>> {
    use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
    let fail = |_| bad("couldn't decrypt it");
    let out = if alg == AES128_CBC {
        cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv).map_err(|_| bad("wrong key length"))?.decrypt_padded_vec::<Pkcs7>(ct).map_err(fail)?
    } else if alg == AES192_CBC {
        cbc::Decryptor::<aes::Aes192>::new_from_slices(key, iv).map_err(|_| bad("wrong key length"))?.decrypt_padded_vec::<Pkcs7>(ct).map_err(fail)?
    } else if alg == AES256_CBC {
        cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv).map_err(|_| bad("wrong key length"))?.decrypt_padded_vec::<Pkcs7>(ct).map_err(fail)?
    } else if alg == DES_EDE3_CBC {
        cbc::Decryptor::<des::TdesEde3>::new_from_slices(key, iv).map_err(|_| bad("wrong key length"))?.decrypt_padded_vec::<Pkcs7>(ct).map_err(fail)?
    } else {
        return Err(bad(format!("it's encrypted with a method Eleonora doesn't read ({alg})")));
    };
    Ok(out)
}

// ------------------------------------------------------------------ MIME pieces

/// A message split into its header lines (each with its folded continuation) and its body.
fn split_message(mime: &[u8]) -> (Vec<String>, Vec<u8>) {
    // the first empty line, whichever line endings the message uses (a file can mix them)
    let crlf_end = find(mime, b"\n\r\n").map(|i| (i, 3));
    let lf_end = find(mime, b"\n\n").map(|i| (i, 2));
    let end = match (crlf_end, lf_end) {
        (Some(a), Some(b)) => Some(if a.0 < b.0 { a } else { b }),
        (a, b) => a.or(b),
    };
    let (head, body) = match end {
        Some((i, n)) => (&mime[..i], mime[i + n..].to_vec()),
        None => (mime, Vec::new()),
    };
    let mut lines: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(head).split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if (line.starts_with(' ') || line.starts_with('\t')) && !lines.is_empty() {
            let last = lines.last_mut().unwrap();
            last.push_str("\r\n");
            last.push_str(line);
        } else if !line.is_empty() {
            lines.push(line.to_string());
        }
    }
    (lines, body)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn header_name(line: &str) -> String {
    line.split(':').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// A header that describes the body (goes inside a signed or encrypted part).
fn is_content_header(line: &str) -> bool {
    let n = header_name(line);
    n.starts_with("content-") || n == "mime-version"
}

fn header<'a>(lines: &'a [String], name: &str) -> Option<&'a str> {
    lines.iter().find(|l| header_name(l) == name).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim())
}

/// A parameter of a header value (`boundary`, `smime-type`, `protocol`), unquoted.
fn param(value: &str, name: &str) -> Option<String> {
    let flat = value.replace("\r\n", " ");
    for part in flat.split(';').skip(1) {
        if let Some((k, v)) = part.split_once('=') {
            if k.trim().eq_ignore_ascii_case(name) {
                return Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

fn media_type(lines: &[String]) -> String {
    header(lines, "content-type").map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase()).unwrap_or_else(|| "text/plain".into())
}

/// Line endings made CR LF (signatures are made over CR LF text, and some programs keep mail
/// with LF alone).
fn crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 40);
    let mut prev = 0u8;
    for &b in bytes {
        if b == b'\n' && prev != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        prev = b;
    }
    out
}

fn base64_lines(bytes: &[u8]) -> String {
    let all = b64().encode(bytes);
    let mut out = String::with_capacity(all.len() + all.len() / 38);
    for chunk in all.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push_str("\r\n");
    }
    out
}

fn decode_body(lines: &[String], body: &[u8]) -> Vec<u8> {
    let cte = header(lines, "content-transfer-encoding").unwrap_or("").to_ascii_lowercase();
    if cte == "base64" {
        let clean: Vec<u8> = body.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
        b64().decode(&clean).unwrap_or_default()
    } else {
        body.to_vec()
    }
}

fn random_hex(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    let _ = getrandom::fill(&mut bytes);
    hex(&bytes)
}

// ------------------------------------------------------------------ sending

/// How a message is to be protected, read from the library before it's sent.
#[derive(Default)]
pub struct Protect {
    /// Signed with this identity.
    pub sign: Option<Identity>,
    /// Encrypted to these certificates (each recipient's and your own).
    pub encrypt: Vec<Vec<u8>>,
}

impl Protect {
    pub fn is_empty(&self) -> bool {
        self.sign.is_none() && self.encrypt.is_empty()
    }
}

/// The message as it goes out: signed, encrypted, or both.
pub fn protect(mime: &[u8], how: &Protect) -> Result<Vec<u8>> {
    let mut out = mime.to_vec();
    if let Some(id) = &how.sign {
        out = sign(&out, id)?;
    }
    if !how.encrypt.is_empty() {
        out = encrypt(&out, &how.encrypt)?;
    }
    Ok(out)
}

/// The top headers and the body's own part (its Content-* headers and the body).
fn split_entity(mime: &[u8]) -> (Vec<String>, Vec<u8>) {
    let (lines, body) = split_message(&crlf(mime));
    let mut entity = String::new();
    let mut outer = Vec::new();
    for l in lines {
        if header_name(&l) == "mime-version" {
            continue;
        }
        if is_content_header(&l) {
            entity.push_str(&l);
            entity.push_str("\r\n");
        } else {
            outer.push(l);
        }
    }
    if !entity.to_ascii_lowercase().contains("content-type:") {
        entity.push_str("Content-Type: text/plain; charset=us-ascii\r\n");
    }
    entity.push_str("\r\n");
    let mut e = entity.into_bytes();
    e.extend_from_slice(&body);
    (outer, e)
}

fn with_headers(outer: &[String], rest: &str, body: &[u8]) -> Vec<u8> {
    let mut out = String::new();
    for l in outer {
        out.push_str(l);
        out.push_str("\r\n");
    }
    out.push_str("MIME-Version: 1.0\r\n");
    out.push_str(rest);
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// Signs: multipart/signed with a detached signature (RFC 8551 § 3.5.3).
pub fn sign(mime: &[u8], id: &Identity) -> Result<Vec<u8>> {
    let (outer, mut entity) = split_entity(mime);
    // the CR LF before the boundary belongs to the boundary, not the signed part
    while entity.ends_with(b"\r\n") {
        entity.truncate(entity.len() - 2);
    }
    let signature = detached_signature(&entity, id)?;
    let boundary = format!("----=_Signed_{}", random_hex(12));
    let rest = format!("Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256;\r\n\tboundary=\"{boundary}\"\r\n\r\n");
    let mut body = format!("This is a digitally signed message in S/MIME format.\r\n\r\n--{boundary}\r\n").into_bytes();
    body.extend_from_slice(&entity);
    body.extend_from_slice(
        format!(
            "\r\n--{boundary}\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7s\"\r\nContent-Description: S/MIME Cryptographic Signature\r\n\r\n{}--{boundary}--\r\n",
            base64_lines(&signature)
        )
        .as_bytes(),
    );
    Ok(with_headers(&outer, &rest, &body))
}

fn detached_signature(content: &[u8], id: &Identity) -> Result<Vec<u8>> {
    let cert = read_cert(&id.cert)?;
    let key = rsa::PrivateKey::from_pkcs8_der(&id.key).map_err(|_| bad("your private key couldn't be read: import your certificate again"))?;
    let digest = sha2::Sha256::digest(content);
    let eci = EncapsulatedContentInfo { econtent_type: ID_DATA, econtent: None };
    let digest_alg = AlgorithmIdentifierOwned { oid: ID_SHA256, parameters: None };
    let mut sib = SignerInfoBuilder::new(SignerIdentifier::IssuerAndSerialNumber(issuer_serial(&cert)), digest_alg.clone(), &eci, Some(&digest)).map_err(bad)?;
    sib.add_signed_attribute(create_signing_time_attribute().map_err(bad)?).map_err(bad)?;
    let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key);
    let mut builder = SignedDataBuilder::new(&eci);
    builder.add_digest_algorithm(digest_alg).map_err(bad)?;
    builder.add_certificate(CertificateChoices::Certificate(cert)).map_err(bad)?;
    for c in &id.chain {
        if let Ok(c) = read_cert(c) {
            builder.add_certificate(CertificateChoices::Certificate(c)).map_err(bad)?;
        }
    }
    builder.add_signer_info::<rsa::pkcs1v15::SigningKey<sha2::Sha256>, rsa::pkcs1v15::Signature>(sib, &signer).map_err(|e| bad(format!("couldn't sign it: {e}")))?;
    builder.build().map_err(bad)?.to_der().map_err(bad)
}

type Rng = rand_core::UnwrapErr<getrandom::SysRng>;
use getrandom::rand_core;

/// Encrypts: application/pkcs7-mime enveloped-data (RFC 8551 § 3.3), AES-256-CBC.
pub fn encrypt(mime: &[u8], recipients: &[Vec<u8>]) -> Result<Vec<u8>> {
    let (outer, entity) = split_entity(mime);
    let mut builder = EnvelopedDataBuilder::<Rng>::new(None, &entity, ContentEncryptionAlgorithm::Aes256Cbc, None).map_err(bad)?;
    for der_bytes in recipients {
        let cert = read_cert(der_bytes)?;
        let key = public_key(&cert)?;
        let rid = RecipientIdentifier::IssuerAndSerialNumber(issuer_serial(&cert));
        builder.add_recipient_info(KeyTransRecipientInfoBuilder::<Rng>::new(rid, KeyEncryptionInfo::Rsa(key)).map_err(bad)?).map_err(bad)?;
    }
    let mut rng = rand_core::UnwrapErr(getrandom::SysRng);
    let enveloped = builder.build_with_rng(&mut rng).map_err(|e| bad(format!("couldn't encrypt it: {e}")))?;
    let ci = ContentInfo { content_type: ID_ENVELOPED_DATA, content: Any::encode_from(&enveloped).map_err(bad)? };
    let der_bytes = ci.to_der().map_err(bad)?;
    let rest = "Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7m\"\r\nContent-Description: S/MIME Encrypted Message\r\n\r\n";
    Ok(with_headers(&outer, rest, base64_lines(&der_bytes).as_bytes()))
}

// ------------------------------------------------------------------ reading

/// What the window says about a message's S/MIME.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct View {
    /// It came encrypted.
    pub encrypted: bool,
    /// It came encrypted and none of your keys opens it (or something else stopped it): why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Signature {
    /// The signature matches the message: nothing was changed after it was signed.
    pub intact: bool,
    /// The certificate is for the address in From.
    pub sender_matches: bool,
    /// The certificate was in date when checked.
    pub in_date: bool,
    /// The signer's certificate (when it was in the message).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert: Option<CertInfo>,
    /// A certificate for this address was kept before and this one is another: it isn't used
    /// for encrypting to them unless you choose it (someone could send a forged signed message
    /// to put their own certificate in its place).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub differs: bool,
    /// Why it couldn't be checked, when it couldn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The certificate's DER (kept in the setting for encrypting to them; not sent to the window).
    #[serde(skip)]
    pub cert_der: Option<Vec<u8>>,
}

impl Signature {
    pub fn good(&self) -> bool {
        self.intact && self.sender_matches && self.in_date
    }
}

/// Looks for S/MIME in a message: a message that isn't signed or encrypted gives None. Else the
/// message as it reads once opened (the top headers kept, the decrypted or signed part as its
/// body) and what was found. `keys` = your identities (key, certificate).
pub fn open(raw: &[u8], keys: &[(Vec<u8>, Vec<u8>)], now: i64) -> Option<(Vec<u8>, View)> {
    let mut current = raw.to_vec();
    let mut view = View::default();
    let mut changed = false;
    let from = {
        let (lines, _) = split_message(raw);
        header(&lines, "from").map(|f| f.to_lowercase()).unwrap_or_default()
    };
    for _ in 0..4 {
        let (lines, body) = split_message(&current);
        let kind = media_type(&lines);
        let ct = header(&lines, "content-type").unwrap_or("").to_string();
        let outer: Vec<String> = lines.iter().filter(|l| !is_content_header(l)).cloned().collect();
        if kind == "multipart/signed" {
            let Some(boundary) = param(&ct, "boundary") else { break };
            let Some((signed, sig_entity)) = signed_parts(&body, &boundary) else { break };
            let (sig_lines, sig_body) = split_message(&sig_entity);
            let sig_der = decode_body(&sig_lines, &sig_body);
            let mut s = check_signature(&sig_der, Some(&signed), now);
            s.sender_matches = s.cert.as_ref().is_some_and(|c| c.addresses.iter().any(|a| from.contains(a.as_str())));
            view.signature = Some(s);
            current = with_entity(&outer, &signed);
            changed = true;
        } else if kind == "application/pkcs7-mime" || kind == "application/x-pkcs7-mime" || (kind == "application/octet-stream" && ct.to_lowercase().contains(".p7m")) {
            let der_bytes = decode_body(&lines, &body);
            let Ok(ci) = ContentInfo::from_der(&der_bytes) else { break };
            if ci.content_type == ID_ENVELOPED_DATA {
                view.encrypted = true;
                changed = true;
                match decrypt(&ci, keys) {
                    Ok(entity) => current = with_entity(&outer, &crlf(&entity)),
                    Err(e) => {
                        view.locked = Some(e.to_string());
                        break;
                    }
                }
            } else if ci.content_type == ID_AUTH_ENVELOPED {
                view.encrypted = true;
                view.locked = Some("it's encrypted with AES-GCM, which Eleonora can't open yet".into());
                changed = true;
                break;
            } else if ci.content_type == ID_SIGNED_DATA {
                // signed with the message inside the signature ("opaque")
                let mut s = check_signature(&der_bytes, None, now);
                s.sender_matches = s.cert.as_ref().is_some_and(|c| c.addresses.iter().any(|a| from.contains(a.as_str())));
                let inner = SignedData::from_der(&ci.content.to_der().unwrap_or_default()).ok().and_then(|sd| sd.encap_content_info.econtent).map(|a| econtent_bytes(&a));
                view.signature = Some(s);
                changed = true;
                match inner {
                    Some(entity) => current = with_entity(&outer, &crlf(&entity)),
                    None => break,
                }
            } else {
                break;
            }
        } else {
            break;
        }
    }
    changed.then_some((current, view))
}

fn econtent_bytes(a: &Any) -> Vec<u8> {
    OctetString::from_der(&a.to_der().unwrap_or_default()).map(|o| o.as_bytes().to_vec()).unwrap_or_else(|_| a.value().to_vec())
}

fn with_entity(outer: &[String], entity: &[u8]) -> Vec<u8> {
    let mut out = String::new();
    for l in outer {
        out.push_str(l);
        out.push_str("\r\n");
    }
    out.push_str("MIME-Version: 1.0\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(entity);
    bytes
}

/// A multipart/signed body's two parts: the signed bytes (exactly, CR LF line endings) and the
/// signature's part.
fn signed_parts(body: &[u8], boundary: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let body = crlf(body);
    let delim = format!("--{boundary}");
    let d = delim.as_bytes();
    let first = find(&body, d)?;
    let start = first + d.len() + find(&body[first + d.len()..], b"\r\n")? + 2;
    let next_rel = find(&body[start..], format!("\r\n{delim}").as_bytes())?;
    let signed = body[start..start + next_rel].to_vec();
    let after = start + next_rel + 2 + d.len();
    let sig_start = after + find(&body[after..], b"\r\n")? + 2;
    let sig_end = find(&body[sig_start..], format!("\r\n{delim}").as_bytes()).map(|i| sig_start + i).unwrap_or(body.len());
    Some((signed, body[sig_start..sig_end].to_vec()))
}

fn decrypt(ci: &ContentInfo, keys: &[(Vec<u8>, Vec<u8>)]) -> Result<Vec<u8>> {
    let ed = EnvelopedData::from_der(&ci.content.to_der().map_err(bad)?).map_err(|_| bad("its encryption couldn't be read"))?;
    if keys.is_empty() {
        return Err(bad("it's encrypted, and no certificate of yours is imported on this computer to open it"));
    }
    let mine: Vec<(rsa::PrivateKey, Option<Certificate>)> =
        keys.iter().filter_map(|(k, c)| rsa::PrivateKey::from_pkcs8_der(k).ok().map(|k| (k, read_cert(c).ok()))).collect();
    let mut content_key = None;
    'found: for ri in ed.recip_infos.0.iter() {
        let RecipientInfo::Ktri(k) = ri else { continue };
        for (key, cert) in &mine {
            // the right key first; a recipient named by key identifier is tried with every key
            if let (RecipientIdentifier::IssuerAndSerialNumber(want), Some(cert)) = (&k.rid, cert) {
                if *want != issuer_serial(cert) {
                    continue;
                }
            }
            let ek = k.enc_key.as_bytes();
            let got = if k.key_enc_alg.oid == RSAES_OAEP {
                key.decrypt(rsa::Oaep::<sha1::Sha1>::new(), ek).or_else(|_| key.decrypt(rsa::Oaep::<sha2::Sha256>::new(), ek))
            } else if k.key_enc_alg.oid == RSA_ENCRYPTION {
                key.decrypt(rsa::Pkcs1v15Encrypt, ek)
            } else {
                continue;
            };
            if let Ok(ck) = got {
                content_key = Some(ck);
                break 'found;
            }
        }
    }
    let ck = content_key.ok_or_else(|| bad("it's encrypted for someone else: none of your certificates on this computer opens it"))?;
    let info = &ed.encrypted_content;
    let iv = info.content_enc_alg.parameters.as_ref().and_then(|p| OctetString::from_der(&p.to_der().ok()?).ok()).ok_or_else(|| bad("its encryption couldn't be read"))?;
    let ct = info.encrypted_content.as_ref().ok_or_else(|| bad("its encrypted part is empty"))?;
    cbc_decrypt(info.content_enc_alg.oid, &ck, iv.as_bytes(), ct.as_bytes())
}

fn digest_of(oid: ObjectIdentifier, bytes: &[u8]) -> Option<Vec<u8>> {
    Some(match oid {
        o if o == ID_SHA256 => sha2::Sha256::digest(bytes).to_vec(),
        o if o == ID_SHA1 => sha1::Sha1::digest(bytes).to_vec(),
        o if o == ID_SHA384 => sha2::Sha384::digest(bytes).to_vec(),
        o if o == ID_SHA512 => sha2::Sha512::digest(bytes).to_vec(),
        _ => return None,
    })
}

fn verify_rsa(digest_alg: ObjectIdentifier, key: rsa::PublicKey, signed: &[u8], sig: &[u8]) -> bool {
    use rsa::signature::Verifier;
    let Ok(sig) = rsa::pkcs1v15::Signature::try_from(sig) else { return false };
    match digest_alg {
        o if o == ID_SHA256 => rsa::pkcs1v15::VerifyingKey::<sha2::Sha256>::new(key).verify(signed, &sig).is_ok(),
        o if o == ID_SHA1 => rsa::pkcs1v15::VerifyingKey::<sha1::Sha1>::new(key).verify(signed, &sig).is_ok(),
        o if o == ID_SHA384 => rsa::pkcs1v15::VerifyingKey::<sha2::Sha384>::new(key).verify(signed, &sig).is_ok(),
        o if o == ID_SHA512 => rsa::pkcs1v15::VerifyingKey::<sha2::Sha512>::new(key).verify(signed, &sig).is_ok(),
        _ => false,
    }
}

/// Checks a CMS signature: over `content` when given (detached), else over the content inside.
fn check_signature(sig_der: &[u8], content: Option<&[u8]>, now: i64) -> Signature {
    let mut s = Signature::default();
    let problem = |s: &mut Signature, why: &str| s.problem = Some(why.to_string());
    let Ok(ci) = ContentInfo::from_der(sig_der) else {
        problem(&mut s, "its signature couldn't be read");
        return s;
    };
    let Ok(sd) = ci.content.to_der().map_err(|_| ()).and_then(|d| SignedData::from_der(&d).map_err(|_| ())) else {
        problem(&mut s, "its signature couldn't be read");
        return s;
    };
    let content: Vec<u8> = match content {
        Some(c) => c.to_vec(),
        None => match &sd.encap_content_info.econtent {
            Some(a) => econtent_bytes(a),
            None => {
                problem(&mut s, "the signed text is missing");
                return s;
            }
        },
    };
    let certs: Vec<(Certificate, Vec<u8>)> = sd
        .certificates
        .iter()
        .flat_map(|set| set.0.iter())
        .filter_map(|c| match c {
            CertificateChoices::Certificate(c) => c.to_der().ok().map(|d| (c.clone(), d)),
            _ => None,
        })
        .collect();
    let Some(si) = sd.signer_infos.0.iter().next() else {
        problem(&mut s, "it has no signature in it");
        return s;
    };
    let signer = certs.iter().find(|(c, _)| match &si.sid {
        SignerIdentifier::IssuerAndSerialNumber(want) => *want == issuer_serial(c),
        SignerIdentifier::SubjectKeyIdentifier(want) => c
            .tbs_certificate()
            .get_extension::<x509_cert::ext::pkix::SubjectKeyIdentifier>()
            .ok()
            .flatten()
            .is_some_and(|(_, ski)| ski.0.as_bytes() == want.0.as_bytes()),
    });
    let Some((cert, cert_der)) = signer else {
        problem(&mut s, "the signer's certificate isn't in the message, so the signature can't be checked");
        return s;
    };
    s.cert = cert_info(cert_der).ok();
    s.cert_der = Some(cert_der.clone());
    s.in_date = s.cert.as_ref().is_some_and(|c| c.not_before <= now && now <= c.not_after);
    if si.signature_algorithm.oid == RSASSA_PSS {
        problem(&mut s, "it's signed with RSA-PSS, which Eleonora can't check yet");
        return s;
    }
    let Ok(key) = public_key(cert) else {
        problem(&mut s, "it's signed with a kind of key Eleonora can't check yet (only RSA)");
        return s;
    };
    let digest_alg = si.digest_alg.oid;
    let Some(digest) = digest_of(digest_alg, &content) else {
        problem(&mut s, "it's signed with a hash Eleonora doesn't know");
        return s;
    };
    s.intact = match &si.signed_attrs {
        Some(attrs) => {
            let md_ok = attrs.iter().filter(|a| a.oid == ID_MESSAGE_DIGEST).flat_map(|a| a.values.iter()).any(|v| v.value() == digest.as_slice());
            let sig_ok = attrs.to_der().is_ok_and(|d| verify_rsa(digest_alg, key, &d, si.signature.as_bytes()));
            md_ok && sig_ok
        }
        None => verify_rsa(digest_alg, key, &content, si.signature.as_bytes()),
    };
    if !s.intact {
        problem(&mut s, "the message was changed after it was signed, or the signature is damaged");
    }
    s
}

// ------------------------------------------------------------------ the library

/// Your certificate as the window lists it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnCert {
    pub address: String,
    #[serde(flatten)]
    pub info: CertInfo,
    /// Its private key is on this computer (signing and opening mail work here).
    pub key_here: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Stored {
    cert: String,
    #[serde(default)]
    chain: Vec<String>,
}

fn key_name(address: &str) -> String {
    format!("smime:{}", address.to_lowercase())
}

impl crate::Library {
    fn smime_map(&self, key: &str) -> Result<std::collections::BTreeMap<String, Stored>> {
        Ok(self.setting(key)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    /// Imports your certificate (a .pfx / .p12 file or PEM text): the key into the credential
    /// store, the certificate for each address it names. Returns what was imported.
    pub fn smime_import(&self, bytes: &[u8], password: &str) -> Result<CertInfo> {
        let id = import(bytes, password)?;
        let info = cert_info(&id.cert)?;
        if info.addresses.is_empty() {
            return Err(bad("the certificate names no email address, so Eleonora can't tell which of your addresses it's for"));
        }
        let mut own = self.smime_map(OWN_SETTING)?;
        for a in &info.addresses {
            crate::graph::store_secret(&key_name(a), &id.key)?;
            own.insert(a.clone(), Stored { cert: b64().encode(&id.cert), chain: id.chain.iter().map(|c| b64().encode(c)).collect() });
        }
        self.set_setting(OWN_SETTING, &serde_json::to_string(&own)?)?;
        Ok(info)
    }

    /// Your certificates, and the ones collected from other people's signed mail.
    pub fn smime_certificates(&self) -> Result<(Vec<OwnCert>, Vec<(String, CertInfo)>)> {
        let own = self
            .smime_map(OWN_SETTING)?
            .into_iter()
            .filter_map(|(address, s)| {
                let der_bytes = b64().decode(&s.cert).ok()?;
                let info = cert_info(&der_bytes).ok()?;
                let key_here = crate::graph::load_secret(&key_name(&address)).is_some();
                Some(OwnCert { address, info, key_here })
            })
            .collect();
        let others = self
            .smime_map(CERTS_SETTING)?
            .into_iter()
            .filter_map(|(a, s)| Some((a, cert_info(&b64().decode(&s.cert).ok()?).ok()?)))
            .collect();
        Ok((own, others))
    }

    /// Removes your certificate for an address (its key leaves this computer's credential store),
    /// or a collected one (`own` false).
    pub fn smime_remove(&self, address: &str, own: bool) -> Result<bool> {
        let key = if own { OWN_SETTING } else { CERTS_SETTING };
        let mut map = self.smime_map(key)?;
        let gone = map.remove(&address.to_lowercase()).is_some();
        if own {
            crate::graph::delete_secret(&key_name(address));
        }
        self.set_setting(key, &serde_json::to_string(&map)?)?;
        Ok(gone)
    }

    /// Adds a certificate someone gave you (a .cer / .crt / PEM file) for encrypting to them.
    pub fn smime_add_certificate(&self, bytes: &[u8]) -> Result<CertInfo> {
        let der_bytes = if bytes.starts_with(b"-----BEGIN") || bytes.windows(11).any(|w| w == b"-----BEGIN ") {
            let (_, certs) = read_pem(bytes, "")?;
            certs.into_iter().next().ok_or_else(|| bad("there's no certificate in it"))?
        } else {
            bytes.to_vec()
        };
        let info = cert_info(&der_bytes)?;
        if info.addresses.is_empty() {
            return Err(bad("the certificate names no email address"));
        }
        public_key(&read_cert(&der_bytes)?)?;
        let mut map = self.smime_map(CERTS_SETTING)?;
        for a in &info.addresses {
            map.insert(a.clone(), Stored { cert: b64().encode(&der_bytes), chain: Vec::new() });
        }
        self.set_setting(CERTS_SETTING, &serde_json::to_string(&map)?)?;
        Ok(info)
    }

    /// Your identities with their keys on this computer (for opening mail).
    fn smime_keys(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let Ok(own) = self.smime_map(OWN_SETTING) else { return Vec::new() };
        let mut out: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        for (address, s) in own {
            if let (Some(key), Ok(cert)) = (crate::graph::load_secret(&key_name(&address)), b64().decode(&s.cert)) {
                if !out.iter().any(|(_, c)| *c == cert) {
                    out.push((key, cert));
                }
            }
        }
        out
    }

    /// A message opened for showing or answering: decrypted and its signature checked when it
    /// has S/MIME (the stored bytes never change). A good signature's certificate is kept for
    /// encrypting to that person.
    pub fn smime_open(&self, raw: &[u8]) -> Option<(Vec<u8>, View)> {
        // (only messages that look like S/MIME ask the credential store for keys)
        let head = &raw[..raw.len().min(16_384)];
        let lower = String::from_utf8_lossy(head).to_ascii_lowercase();
        if !lower.contains("pkcs7") && !lower.contains("multipart/signed") && !lower.contains(".p7m") {
            return None;
        }
        let keys = if lower.contains("pkcs7-mime") || lower.contains(".p7m") { self.smime_keys() } else { Vec::new() };
        let (bytes, mut view) = open(raw, &keys, crate::library::now())?;
        if let Some(sig) = view.signature.as_mut().filter(|s| s.good()) {
            if let (Some(der_bytes), Some(info)) = (sig.cert_der.clone(), sig.cert.clone()) {
                sig.differs = self.smime_remember(&info, &der_bytes, false).unwrap_or(false);
            }
        }
        Some((bytes, view))
    }

    /// Keeps a signer's certificate for encrypting to them: for an address with none kept yet
    /// (or always, when `replace`: the user chose it). Returns whether another one is kept for
    /// one of its addresses and was left in place.
    fn smime_remember(&self, info: &CertInfo, der_bytes: &[u8], replace: bool) -> Result<bool> {
        let mut map = self.smime_map(CERTS_SETTING)?;
        let encoded = b64().encode(der_bytes);
        let (mut changed, mut differs) = (false, false);
        for a in &info.addresses {
            match map.get(a) {
                Some(old) if old.cert == encoded => {}
                Some(_) if !replace => differs = true,
                _ => {
                    map.insert(a.clone(), Stored { cert: encoded.clone(), chain: Vec::new() });
                    changed = true;
                }
            }
        }
        if changed {
            self.set_setting(CERTS_SETTING, &serde_json::to_string(&map)?)?;
        }
        Ok(differs)
    }

    /// Uses the certificate a message was signed with for encrypting to its signer from now on,
    /// in place of the one kept (the user's choice, after the window said it's another one).
    pub fn smime_use_signers_certificate(&self, id: i64) -> Result<CertInfo> {
        let raw = self.raw_message_shown(id)?.0;
        let (_, view) = open(&raw, &self.smime_keys(), crate::library::now()).ok_or_else(|| bad("that message isn't signed"))?;
        let sig = view.signature.filter(|s| s.good()).ok_or_else(|| bad("its signature isn't good, so its certificate isn't used"))?;
        let (der_bytes, info) = (sig.cert_der.unwrap_or_default(), sig.cert.unwrap_or_default());
        self.smime_remember(&info, &der_bytes, true)?;
        Ok(info)
    }

    /// What signing and encrypting a message needs, read before it's sent: your key and
    /// certificate for `from`, and a certificate for every recipient (and you). Says who's
    /// missing.
    pub fn smime_plan(&self, from: &str, recipients: &[String], sign: bool, encrypt: bool) -> Result<Protect> {
        let mut how = Protect::default();
        if !sign && !encrypt {
            return Ok(how);
        }
        let own = self.smime_map(OWN_SETTING)?;
        let from = from.to_lowercase();
        let mine = own.get(&from);
        if sign {
            let s = mine.ok_or_else(|| bad(format!("To sign, import your certificate for {from} first (Settings ▸ Privacy and security ▸ Certificates)")))?;
            let key = crate::graph::load_secret(&key_name(&from))
                .ok_or_else(|| bad(format!("Your certificate for {from} is known, but its private key isn't on this computer: import it here too")))?;
            how.sign = Some(Identity {
                key,
                cert: b64().decode(&s.cert).map_err(bad)?,
                chain: s.chain.iter().filter_map(|c| b64().decode(c).ok()).collect(),
            });
        }
        if encrypt {
            let others = self.smime_map(CERTS_SETTING)?;
            let mut missing = Vec::new();
            for r in recipients {
                let r = r.to_lowercase();
                match others.get(&r).or_else(|| own.get(&r)) {
                    Some(s) => how.encrypt.push(b64().decode(&s.cert).map_err(bad)?),
                    None => missing.push(r),
                }
            }
            if !missing.is_empty() {
                return Err(bad(format!(
                    "It can't be encrypted: there's no certificate for {}. Once someone sends you a signed message, Eleonora keeps their certificate. Or send it without encrypting.",
                    missing.join(", ")
                )));
            }
            // you can read your own Sent copy
            match mine {
                Some(s) => how.encrypt.push(b64().decode(&s.cert).map_err(bad)?),
                None => return Err(bad(format!("To encrypt, import your certificate for {from} first, so you can read the copy in Sent"))),
            }
            how.encrypt.dedup();
        }
        Ok(how)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/smime").join(name)).unwrap()
    }

    fn now() -> i64 {
        1_800_000_000
    }

    #[test]
    fn certificate_files_import_with_their_keys() {
        let ann = import(&fixture("ann-aes.pfx"), "secret").unwrap();
        assert_eq!(cert_info(&ann.cert).unwrap().addresses, vec!["ann@example.com"]);
        let bob = import(&fixture("bob-3des.pfx"), "hunter2").unwrap();
        let info = cert_info(&bob.cert).unwrap();
        assert_eq!(info.addresses, vec!["bob@example.com"]);
        assert!(info.self_signed);
        assert!(import(&fixture("ann-aes.pfx"), "wrong").err().unwrap().to_string().contains("password"));
        // PEM: a certificate and its key (made here: no key file is kept in the source)
        let key = rsa::PrivateKey::from_pkcs8_der(&ann.key).unwrap();
        let mut pem = String::from_utf8(fixture("ann.crt")).unwrap();
        pem.push_str(&key.to_pkcs8_pem(der::pem::LineEnding::LF).unwrap());
        let again = import(pem.as_bytes(), "").unwrap();
        assert_eq!(again.cert, ann.cert);
    }

    #[test]
    fn mail_signed_by_openssl_is_checked_and_a_change_is_caught() {
        let raw = fixture("bob-signed.eml");
        let (opened, view) = open(&raw, &[], now()).unwrap();
        let s = view.signature.unwrap();
        assert!(s.good(), "{s:?}");
        assert!(String::from_utf8_lossy(&opened).contains("Hello Ann, this is signed."));
        let changed = String::from_utf8(raw).unwrap().replace("Hello Ann", "Hello Dan");
        let s = open(changed.as_bytes(), &[], now()).unwrap().1.signature.unwrap();
        assert!(!s.intact);
        let (opened, view) = open(&fixture("bob-opaque.eml"), &[], now()).unwrap();
        assert!(view.signature.unwrap().good());
        assert!(String::from_utf8_lossy(&opened).contains("Hello Ann, this is signed."));
    }

    #[test]
    fn mail_encrypted_by_openssl_opens_with_the_right_key_only() {
        let ann = import(&fixture("ann-aes.pfx"), "secret").unwrap();
        let bob = import(&fixture("bob-3des.pfx"), "hunter2").unwrap();
        for f in ["to-ann-aes.eml", "to-ann-3des.eml"] {
            let (opened, view) = open(&fixture(f), &[(ann.key.clone(), ann.cert.clone())], now()).unwrap();
            assert!(view.encrypted && view.locked.is_none(), "{f}: {view:?}");
            assert!(String::from_utf8_lossy(&opened).contains("Secret for Ann only."), "{f}");
            let (_, view) = open(&fixture(f), &[(bob.key.clone(), bob.cert.clone())], now()).unwrap();
            assert!(view.locked.is_some());
        }
    }

    #[test]
    fn what_eleonora_signs_and_encrypts_opens_again() {
        let ann = import(&fixture("ann-aes.pfx"), "secret").unwrap();
        let bob = import(&fixture("bob-3des.pfx"), "hunter2").unwrap();
        let mime = b"From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Plans\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nSee you at noon.\r\n";
        let how = Protect { sign: Some(Identity { key: ann.key.clone(), cert: ann.cert.clone(), chain: vec![] }), encrypt: vec![bob.cert.clone(), ann.cert.clone()] };
        let out = protect(mime, &how).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Subject: Plans") && text.contains("application/pkcs7-mime") && !text.contains("See you"));
        let (opened, view) = open(&out, &[(bob.key.clone(), bob.cert.clone())], now()).unwrap();
        assert!(view.encrypted && view.locked.is_none());
        let s = view.signature.unwrap();
        assert!(s.good(), "{s:?}");
        assert!(String::from_utf8_lossy(&opened).contains("See you at noon."));
        // Ann can read her own Sent copy
        assert!(open(&out, &[(ann.key.clone(), ann.cert.clone())], now()).unwrap().1.locked.is_none());
        // signed only
        let signed = sign(mime, how.sign.as_ref().unwrap()).unwrap();
        let (_, view) = open(&signed, &[], now()).unwrap();
        assert!(view.signature.unwrap().good() && !view.encrypted);
    }

    /// Writes a signed and an encrypted message for checking with another program:
    /// `ELEONORA_SMIME_OUT=<folder> cargo test -p eleonora-core --lib write_samples -- --ignored`,
    /// then `openssl smime -verify -noverify -in signed.eml` and `openssl smime -decrypt`.
    #[test]
    #[ignore]
    fn write_samples() {
        let out = std::path::PathBuf::from(std::env::var("ELEONORA_SMIME_OUT").unwrap());
        let ann = import(&fixture("ann-aes.pfx"), "secret").unwrap();
        let bob = import(&fixture("bob-3des.pfx"), "hunter2").unwrap();
        let mime = b"From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Plans\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSee you at noon.\r\n";
        let id = Identity { key: ann.key.clone(), cert: ann.cert.clone(), chain: vec![] };
        std::fs::write(out.join("signed.eml"), sign(mime, &id).unwrap()).unwrap();
        std::fs::write(out.join("encrypted.eml"), encrypt(mime, &[bob.cert.clone()]).unwrap()).unwrap();
    }
}
