use anyhow::{Result, bail, ensure};
use bytes::{BufMut, Bytes, BytesMut};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, Tag, aead::AeadInPlace};
use hmac::{Hmac, Mac};
use rand::{RngCore, rngs::OsRng};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

pub(crate) const MAGIC_DIRECT: u8 = 0xC1;
pub(crate) const HEADER_LEN: usize = 10;
pub(crate) const TAG_LEN: usize = 16;
pub(crate) const MAX_PLAINTEXT: usize = 1174;
pub(crate) const MAX_DATAGRAM: usize = HEADER_LEN + MAX_PLAINTEXT + TAG_LEN;
const REPLAY_WINDOW: u64 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Role {
    Host = 0,
    Viewer = 1,
}

impl Role {
    pub fn as_byte(self) -> u8 {
        self as u8
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Host => Self::Viewer,
            Self::Viewer => Self::Host,
        }
    }

    pub fn from_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Host),
            1 => Some(Self::Viewer),
            _ => None,
        }
    }
}

pub(crate) struct EphemeralKey {
    secret: StaticSecret,
    public: PublicKey,
}

impl EphemeralKey {
    pub fn generate() -> Self {
        let mut raw = [0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let secret = StaticSecret::from(raw);
        let public = PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.public.to_bytes()
    }

    pub fn derive(
        self,
        peer_public: [u8; 32],
        session_id: [u8; 16],
        role: Role,
    ) -> Result<CryptoSession> {
        let peer_pk = PublicKey::from(peer_public);
        let shared = self.secret.diffie_hellman(&peer_pk);
        ensure!(shared.was_contributory(), "密钥协商无效");

        let prk = hmac_sha256(&session_id, &[shared.as_bytes()]);
        let (viewer_pk, host_pk) = match role {
            Role::Viewer => (self.public.as_bytes(), peer_pk.as_bytes()),
            Role::Host => (peer_pk.as_bytes(), self.public.as_bytes()),
        };
        let key_h2v = hkdf_expand_32(&prk, b"raydesk-native-v1-h2v", viewer_pk, host_pk);
        let key_v2h = hkdf_expand_32(&prk, b"raydesk-native-v1-v2h", viewer_pk, host_pk);
        let iv_h2v_full = hkdf_expand_32(&prk, b"raydesk-native-v1-iv-h2v", viewer_pk, host_pk);
        let iv_v2h_full = hkdf_expand_32(&prk, b"raydesk-native-v1-iv-v2h", viewer_pk, host_pk);
        let iv_h2v: [u8; 4] = iv_h2v_full[..4].try_into().unwrap();
        let iv_v2h: [u8; 4] = iv_v2h_full[..4].try_into().unwrap();

        let (send_key, send_iv, send_dir, recv_key, recv_iv, recv_dir) = match role {
            Role::Host => (key_h2v, iv_h2v, 0u8, key_v2h, iv_v2h, 1u8),
            Role::Viewer => (key_v2h, iv_v2h, 1u8, key_h2v, iv_h2v, 0u8),
        };

        Ok(CryptoSession {
            send_cipher: ChaCha20Poly1305::new((&send_key).into()),
            recv_cipher: ChaCha20Poly1305::new((&recv_key).into()),
            send_iv,
            recv_iv,
            send_dir,
            recv_dir,
            send_seq: 1,
            replay: ReplayWindow::default(),
        })
    }
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).unwrap();
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

fn hkdf_expand_32(
    prk: &[u8; 32],
    label: &[u8],
    viewer_pk: &[u8; 32],
    host_pk: &[u8; 32],
) -> [u8; 32] {
    hmac_sha256(prk, &[label, viewer_pk, host_pk, &[0x01]])
}

#[derive(Default)]
struct ReplayWindow {
    highest: u64,
    bitmap: [u64; 8],
}

impl ReplayWindow {
    fn would_reject(&self, seq: u64) -> bool {
        if seq == 0 {
            return true;
        }
        if self.highest == 0 || seq > self.highest {
            return false;
        }
        let diff = self.highest - seq;
        if diff >= REPLAY_WINDOW {
            return true;
        }
        let word = (diff / 64) as usize;
        let bit = (diff % 64) as u32;
        (self.bitmap[word] >> bit) & 1 != 0
    }

    fn accept(&mut self, seq: u64) {
        if self.highest == 0 {
            self.highest = seq;
            self.bitmap = [0; 8];
            self.bitmap[0] = 1;
            return;
        }
        if seq > self.highest {
            let shift = seq - self.highest;
            if shift >= REPLAY_WINDOW {
                self.bitmap = [0; 8];
            } else {
                let word_shift = (shift / 64) as usize;
                let bit_shift = (shift % 64) as u32;
                let mut next = [0u64; 8];
                for i in (word_shift..8).rev() {
                    let lo = self.bitmap[i - word_shift] << bit_shift;
                    let hi = if bit_shift > 0 && i > word_shift {
                        self.bitmap[i - word_shift - 1] >> (64 - bit_shift)
                    } else {
                        0
                    };
                    next[i] = lo | hi;
                }
                self.bitmap = next;
            }
            self.bitmap[0] |= 1;
            self.highest = seq;
        } else {
            let diff = self.highest - seq;
            if diff < REPLAY_WINDOW {
                let word = (diff / 64) as usize;
                let bit = (diff % 64) as u32;
                self.bitmap[word] |= 1u64 << bit;
            }
        }
    }
}

pub(crate) struct CryptoSession {
    send_cipher: ChaCha20Poly1305,
    recv_cipher: ChaCha20Poly1305,
    send_iv: [u8; 4],
    recv_iv: [u8; 4],
    send_dir: u8,
    recv_dir: u8,
    send_seq: u64,
    replay: ReplayWindow,
}

impl CryptoSession {
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Bytes> {
        ensure!(plaintext.len() <= MAX_PLAINTEXT, "明文分片超出 MTU 限制");
        ensure!(self.send_seq < u64::MAX, "会话序号已耗尽");
        let seq = self.send_seq;
        self.send_seq += 1;

        let seq_bytes = seq.to_be_bytes();
        let mut aad = [0u8; HEADER_LEN];
        aad[0] = MAGIC_DIRECT;
        aad[1] = self.send_dir;
        aad[2..10].copy_from_slice(&seq_bytes);

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[..4].copy_from_slice(&self.send_iv);
        nonce_bytes[4..12].copy_from_slice(&seq_bytes);

        let mut buf = BytesMut::with_capacity(HEADER_LEN + plaintext.len() + TAG_LEN);
        buf.put_slice(&aad);
        buf.put_slice(plaintext);
        let tag = self
            .send_cipher
            .encrypt_in_place_detached(
                Nonce::from_slice(&nonce_bytes),
                &aad,
                &mut buf[HEADER_LEN..],
            )
            .map_err(|_| anyhow::anyhow!("数据包加密失败"))?;
        buf.put_slice(&tag);
        Ok(buf.freeze())
    }

    pub fn decrypt(&mut self, datagram: &[u8]) -> Result<Bytes> {
        if datagram.len() < HEADER_LEN + TAG_LEN || datagram.len() > MAX_DATAGRAM {
            bail!("数据包长度无效");
        }
        if datagram[0] != MAGIC_DIRECT || datagram[1] != self.recv_dir {
            bail!("数据包头或方向无效");
        }
        let seq_bytes: [u8; 8] = datagram[2..10].try_into().unwrap();
        let seq = u64::from_be_bytes(seq_bytes);
        if self.replay.would_reject(seq) {
            bail!("重放或过期数据包");
        }

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[..4].copy_from_slice(&self.recv_iv);
        nonce_bytes[4..12].copy_from_slice(&seq_bytes);

        let ct_end = datagram.len() - TAG_LEN;
        let tag = Tag::from_slice(&datagram[ct_end..]);
        let mut plain = BytesMut::from(&datagram[HEADER_LEN..ct_end]);
        self.recv_cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(&nonce_bytes),
                &datagram[..HEADER_LEN],
                &mut plain,
                tag,
            )
            .map_err(|_| anyhow::anyhow!("数据包认证失败"))?;
        self.replay.accept(seq);
        Ok(plain.freeze())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (CryptoSession, CryptoSession) {
        let sid = [0x42u8; 16];
        let host_k = EphemeralKey::generate();
        let viewer_k = EphemeralKey::generate();
        let h_pk = host_k.public_bytes();
        let v_pk = viewer_k.public_bytes();
        let host = host_k.derive(v_pk, sid, Role::Host).unwrap();
        let viewer = viewer_k.derive(h_pk, sid, Role::Viewer).unwrap();
        (host, viewer)
    }

    #[test]
    fn x25519_hkdf_aead_round_trips_both_directions_and_rejects_low_order_keys() {
        let key = EphemeralKey::generate();
        assert!(key.derive([0u8; 32], [1u8; 16], Role::Host).is_err());

        let (mut host, mut viewer) = pair();
        let h2v = host.encrypt(b"video-frame").unwrap();
        assert_eq!(h2v[0], MAGIC_DIRECT);
        assert_eq!(h2v[1], 0);
        // Reflection back to sender is rejected by direction check.
        assert!(host.decrypt(&h2v).is_err());
        assert_eq!(&viewer.decrypt(&h2v).unwrap()[..], b"video-frame");

        let v2h = viewer.encrypt(b"input-event").unwrap();
        assert_eq!(v2h[1], 1);
        assert!(viewer.decrypt(&v2h).is_err());
        assert_eq!(&host.decrypt(&v2h).unwrap()[..], b"input-event");

        // Max plaintext boundary works; 1 byte over fails.
        let max = vec![0xAB; MAX_PLAINTEXT];
        let enc = host.encrypt(&max).unwrap();
        assert_eq!(enc.len(), MAX_DATAGRAM);
        assert_eq!(&viewer.decrypt(&enc).unwrap()[..], max.as_slice());
        assert!(host.encrypt(&vec![0u8; MAX_PLAINTEXT + 1]).is_err());
    }

    #[test]
    fn tamper_and_512_packet_sliding_anti_replay_window_enforce_post_aead_updates() {
        let (mut host, mut viewer) = pair();

        let p1 = host.encrypt(b"pkt-1").unwrap();
        let mut pkts = Vec::new();
        for i in 2..=600u64 {
            pkts.push(host.encrypt(format!("pkt-{i}").as_bytes()).unwrap());
        }

        // Tamper ciphertext, AAD, and tag.
        let mut bad_ct = p1.to_vec();
        bad_ct[HEADER_LEN] ^= 0x01;
        assert!(viewer.decrypt(&bad_ct).is_err());

        let mut bad_hdr = p1.to_vec();
        bad_hdr[1] |= 0x80;
        assert!(viewer.decrypt(&bad_hdr).is_err());

        let mut bad_tag = p1.to_vec();
        *bad_tag.last_mut().unwrap() ^= 0xFF;
        assert!(viewer.decrypt(&bad_tag).is_err());

        // Forged high sequence packet with invalid tag must NOT shift the replay window.
        let mut forged = p1.to_vec();
        forged[2..10].copy_from_slice(&10_000u64.to_be_bytes());
        assert!(viewer.decrypt(&forged).is_err());

        // Original seq=1 still decrypts cleanly after forged packet!
        assert_eq!(&viewer.decrypt(&p1).unwrap()[..], b"pkt-1");
        // Duplicate seq=1 is rejected.
        assert!(viewer.decrypt(&p1).is_err());

        // Accept seq=550, then verify seq=39 (diff = 511) is accepted while seq=38 (diff = 512) is rejected.
        let p550 = &pkts[550 - 2];
        assert_eq!(&viewer.decrypt(p550).unwrap()[..], b"pkt-550");

        let p39 = &pkts[39 - 2];
        let p38 = &pkts[38 - 2];
        assert_eq!(&viewer.decrypt(p39).unwrap()[..], b"pkt-39");
        assert!(viewer.decrypt(p39).is_err());
        assert!(viewer.decrypt(p38).is_err());

        // Out-of-order seq=100 within window works once, then duplicate rejected.
        let p100 = &pkts[100 - 2];
        assert_eq!(&viewer.decrypt(p100).unwrap()[..], b"pkt-100");
        assert!(viewer.decrypt(p100).is_err());
    }
}
