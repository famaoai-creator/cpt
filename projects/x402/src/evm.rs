//! What an EVM payer signs: EIP-3009 `TransferWithAuthorization` as EIP-712 typed data, the
//! default of x402's `exact` scheme on `eip155` networks. The transfer is one amount to one
//! address, once, until one time; whoever submits it can change none of these.
use k256::ecdsa::SigningKey;
use sha3::{Digest, Keccak256};
use std::fmt;

fn keccak(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Keccak256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn hex(b: &[u8]) -> String {
    format!("0x{}", cpt_client::hex(b))
}

/// `0x` and exactly `N` bytes of hex, in either case.
fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let h = s.strip_prefix("0x")?.as_bytes();
    if h.len() != 2 * N || !h.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut out = [0; N];
    for (o, pair) in out.iter_mut().zip(h.chunks(2)) {
        *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

pub fn is_transaction(s: &str) -> bool {
    unhex::<32>(s).is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Address([u8; 20]);

impl Address {
    /// An address in one case, or with the checksum of EIP-55: a mistyped one is refused.
    pub fn parse(s: &str) -> Option<Address> {
        let a = Address(unhex(s)?);
        let (upper, lower) = (s[2..].bytes().any(|b| b.is_ascii_uppercase()), s[2..].bytes().any(|b| b.is_ascii_lowercase()));
        (!(upper && lower) || a.to_string() == s).then_some(a)
    }

    fn word(self) -> [u8; 32] {
        let mut w = [0; 32];
        w[12..].copy_from_slice(&self.0);
        w
    }
}

impl fmt::Display for Address {
    /// With the checksum of EIP-55.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let plain = cpt_client::hex(self.0);
        let sum = keccak(&[plain.as_bytes()]);
        f.write_str("0x")?;
        for (i, c) in plain.chars().enumerate() {
            let nibble = sum[i / 2] >> (4 * (1 - i % 2)) & 15;
            write!(f, "{}", if nibble >= 8 { c.to_ascii_uppercase() } else { c })?;
        }
        Ok(())
    }
}

/// A token contract as EIP-712 names it.
pub struct Domain {
    pub name: String,
    pub version: String,
    pub chain: u64,
    pub contract: Address,
}

#[derive(Clone)]
pub struct Transfer {
    pub from: Address,
    pub to: Address,
    pub value: u128,
    /// Valid until this time, exclusive. Its `validAfter` is always 0.
    pub before: u64,
    pub nonce: [u8; 32],
}

fn number(n: u128) -> [u8; 32] {
    let mut w = [0; 32];
    w[16..].copy_from_slice(&n.to_be_bytes());
    w
}

fn digest(d: &Domain, t: &Transfer, after: u64) -> [u8; 32] {
    let domain = keccak(&[
        &keccak(&[b"EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)"]),
        &keccak(&[d.name.as_bytes()]),
        &keccak(&[d.version.as_bytes()]),
        &number(d.chain.into()),
        &d.contract.word(),
    ]);
    let message = keccak(&[
        &keccak(&[b"TransferWithAuthorization(address from,address to,uint256 value,uint256 validAfter,uint256 validBefore,bytes32 nonce)"]),
        &t.from.word(),
        &t.to.word(),
        &number(t.value),
        &number(after.into()),
        &number(t.before.into()),
        &t.nonce,
    ]);
    keccak(&[b"\x19\x01", &domain, &message])
}

impl Transfer {
    pub fn nonce_hex(&self) -> String {
        hex(&self.nonce)
    }
}

/// An attempt's own nonce: were the attempt ever sent twice, the token contract would still
/// make the transfer once.
pub fn nonce(attempt: &str) -> [u8; 32] {
    keccak(&[b"cpt-x402 nonce\0", attempt.as_bytes()])
}

/// The wallet's private key. It has no `Debug` and no `Display`: only signatures leave it.
pub struct Key(SigningKey);

impl Key {
    /// 32 bytes of hex, with or without `0x`.
    pub fn parse(s: &str) -> Option<Key> {
        let bytes = unhex::<32>(&format!("0x{}", s.strip_prefix("0x").unwrap_or(s)))?;
        SigningKey::from_slice(&bytes).ok().map(Key)
    }

    pub fn address(&self) -> Address {
        address_of(self.0.verifying_key())
    }

    /// The 65 bytes `r || s || v` of the transfer.
    pub fn sign(&self, d: &Domain, t: &Transfer) -> Option<String> {
        self.sign_digest(&digest(d, t, 0))
    }

    fn sign_digest(&self, digest: &[u8; 32]) -> Option<String> {
        // Deterministic (RFC 6979), and always the low `s` that token contracts require.
        let (sig, v) = self.0.sign_prehash_recoverable(digest).ok()?;
        let mut out = sig.to_bytes().to_vec();
        out.push(27 + v.to_byte());
        Some(hex(&out))
    }
}

fn address_of(key: &k256::ecdsa::VerifyingKey) -> Address {
    let point = key.to_encoded_point(false);
    let hash = keccak(&[&point.as_bytes()[1..]]);
    let mut a = [0; 20];
    a.copy_from_slice(&hash[12..]);
    Address(a)
}

/// Who signed `t`: what a seller checks.
#[cfg(test)]
pub fn signer(d: &Domain, t: &Transfer, after: u64, signature: &str) -> Option<Address> {
    use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
    let s = unhex::<65>(signature)?;
    let sig = Signature::from_slice(&s[..64]).ok()?;
    let v = RecoveryId::from_byte(s[64].checked_sub(27)?)?;
    VerifyingKey::recover_from_prehash(&digest(d, t, after), &sig, v).ok().map(|k| address_of(&k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Address {
        Address::parse(s).unwrap()
    }

    fn usdc() -> Domain {
        Domain { name: "USDC".into(), version: "2".into(), chain: 84532, contract: at("0x036CbD53842c5426634e7929541eC2318f3dCF7e") }
    }

    /// The example of x402's specification (version 2, section 5.2.1).
    fn example() -> Transfer {
        Transfer {
            from: at("0x857b06519E91e3A54538791bDbb0E22373e36b66"),
            to: at("0x209693Bc6afc0C5328bA36FaF03C514EF312287C"),
            value: 10000,
            before: 1740672154,
            nonce: unhex("0xf3746613c2d920b5fdabc0856f2aeb2d4f88ee6037b8cc5d04a71a4462f13480").unwrap(),
        }
    }
    const AFTER: u64 = 1740672089;

    #[test]
    fn the_specification_s_own_signature_is_its_payer_s() {
        let sig = "0x2d6a7588d6acca505cbf0d9a4a227e0c52c6c34008c8e8986a1283259764173608a2ce6496642e377d6da8dbbf5836e9bd15092f9ecab05ded3d6293af148b571c";
        assert!(signer(&usdc(), &example(), AFTER, sig) == Some(example().from));
        // Anything else that is signed over gives another signer.
        let differs = |d: Domain, t: Transfer, after| assert!(signer(&d, &t, after, sig) != Some(example().from));
        differs(Domain { name: "USD Coin".into(), ..usdc() }, example(), AFTER);
        differs(Domain { version: "1".into(), ..usdc() }, example(), AFTER);
        differs(Domain { chain: 8453, ..usdc() }, example(), AFTER);
        differs(Domain { contract: example().to, ..usdc() }, example(), AFTER);
        differs(usdc(), Transfer { to: example().from, ..example() }, AFTER);
        differs(usdc(), Transfer { value: 10001, ..example() }, AFTER);
        differs(usdc(), Transfer { before: 1740672155, ..example() }, AFTER);
        differs(usdc(), Transfer { nonce: [0; 32], ..example() }, AFTER);
        differs(usdc(), example(), AFTER + 1);
    }

    #[test]
    fn a_signature_is_the_one_another_implementation_makes() {
        // eth-account 0.14.0, over the specification's example paid by this public test key.
        let key = Key::parse(&"46".repeat(32)).unwrap();
        assert_eq!(key.address().to_string(), "0x9d8A62f656a8d1615C1294fd71e9CFb3E4855A4F");
        let t = Transfer { from: key.address(), ..example() };
        let d = digest(&usdc(), &t, AFTER);
        assert_eq!(hex(&d), "0xd11f1fb6f95e521838858254326d198cfc84c37a192e789a5028d17c60d95574");
        assert_eq!(
            key.sign_digest(&d).unwrap(),
            "0x1d506dbbc2719e00b362a555ac24207025875462d014b98b77ea776289af1b35014ae5e6ad26a9566c450c12f85a5d5dd83eb79ca91e0c8bffd87f4ed4cf20501b"
        );
        let signed = key.sign(&usdc(), &t).unwrap();
        assert!(signer(&usdc(), &t, 0, &signed) == Some(key.address()));
    }

    #[test]
    fn a_mistyped_address_or_key_is_refused() {
        let ok = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C";
        assert_eq!(at(ok).to_string(), ok);
        assert!(at(&ok.to_lowercase()) == at(ok));
        for bad in ["0x209693BC6afc0C5328bA36FaF03C514EF312287C", "209693Bc6afc0C5328bA36FaF03C514EF312287C", "0x2096", "", "0xあ"] {
            assert!(Address::parse(bad).is_none(), "{bad}");
        }
        assert!(Key::parse(&format!("0x{}", "46".repeat(32))).is_some());
        for bad in ["00".repeat(32), "ff".repeat(32), "46".repeat(31), "+4".repeat(32), String::new()] {
            assert!(Key::parse(&bad).is_none());
        }
    }
}
