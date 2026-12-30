"""Computes the expected values in known_answers.rs without using any of Daze's Rust code.

HPKE is written out from RFC 9180 on top of the `cryptography` package, and XChaCha20-Poly1305
comes from libsodium through PyNaCl. Needs both packages, in a virtual environment.
"""

import hashlib
import hmac
import struct

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from nacl.bindings import crypto_aead_xchacha20poly1305_ietf_encrypt as xchacha


class Rng:
    """The same stream as TestRng in common/mod.rs."""

    def __init__(self, seed):
        self.seed, self.counter, self.buffer = seed, 0, b""

    def take(self, n):
        while len(self.buffer) < n:
            self.buffer += hashlib.sha256(struct.pack(">QQ", self.seed, self.counter)).digest()
            self.counter += 1
        out, self.buffer = self.buffer[:n], self.buffer[n:]
        return out


u32 = lambda n: struct.pack(">I", n)
u64 = lambda n: struct.pack(">Q", n)
i64 = lambda n: struct.pack(">q", n)
mac = lambda key, data: hmac.new(key, data, hashlib.sha256).digest()


def fields(label, *values):
    return b"".join(u64(len(v)) + v for v in (label.encode(), *values))


def expand(prk, info, length):
    out, block, i = b"", b"", 1
    while len(out) < length:
        block = mac(prk, block + info + bytes([i]))
        out, i = out + block, i + 1
    return out[:length]


def hkdf(ikm, label, salt=b""):
    return expand(mac(salt or bytes(32), ikm), label.encode(), 32)


def hpke_seal(recipient, info, plaintext, rng, psk=b"", psk_id=b""):
    kem = b"KEM" + struct.pack(">H", 0x20)
    suite = b"HPKE" + struct.pack(">HHH", 0x20, 1, 3)

    def l_extract(suite, salt, label, ikm):
        return mac(salt or bytes(32), b"HPKE-v1" + suite + label + ikm)

    def l_expand(suite, prk, label, info, n):
        return expand(prk, struct.pack(">H", n) + b"HPKE-v1" + suite + label + info, n)

    dkp = l_extract(kem, b"", b"dkp_prk", rng.take(32))
    ephemeral = X25519PrivateKey.from_private_bytes(l_expand(kem, dkp, b"sk", b"", 32))
    enc = ephemeral.public_key().public_bytes_raw()
    dh = ephemeral.exchange(X25519PublicKey.from_public_bytes(recipient))
    prk = l_extract(kem, b"", b"eae_prk", dh)
    shared = l_expand(kem, prk, b"shared_secret", enc + recipient, 32)
    context = (
        bytes([1 if psk else 0])
        + l_extract(suite, b"", b"psk_id_hash", psk_id)
        + l_extract(suite, b"", b"info_hash", info)
    )
    secret = l_extract(suite, shared, b"secret", psk)
    key = l_expand(suite, secret, b"key", context, 32)
    nonce = l_expand(suite, secret, b"base_nonce", context, 12)
    return enc, ChaCha20Poly1305(key).encrypt(nonce, plaintext, b"")


ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"


def base32(data):
    bits = "".join(f"{b:08b}" for b in data)
    bits += "0" * (-len(bits) % 5)
    return "".join(ALPHABET[int(bits[i : i + 5], 2)] for i in range(0, len(bits), 5))


class Device:
    def __init__(self, secret):
        self.ed = Ed25519PrivateKey.from_private_bytes(secret[:32])
        x = X25519PrivateKey.from_private_bytes(secret[32:])
        self.signing = self.ed.public_key().public_bytes_raw()
        self.sealing = x.public_key().public_bytes_raw()
        self.public = self.signing + self.sealing
        self.id = hashlib.sha256(
            fields("daze device id v1", self.signing, self.sealing)
        ).digest()[:16]


def show(name, value):
    text = value if isinstance(value, str) else value.hex()
    if len(text) > 500:
        text = "sha256 " + hashlib.sha256(value).hexdigest()
    print(f"{name}: {text}")


account = bytes(range(16))
account_key = bytes(range(0x20, 0x40))
generation = 7
alert_key = hkdf(account_key, "daze alert key v1")
record_key = hkdf(account_key, "daze record key v1")
id_key = hkdf(account_key, "daze id key v1")
show("alert key", alert_key)
show("record key", record_key)
show("id key", id_key)

calendar = mac(id_key, fields("daze calendar id v1", b"google:me@example.com"))[:16]
record = mac(id_key, fields("daze record id v1", b"\x01", b"rule-1"))[:16]
snoozed = mac(
    id_key,
    fields("daze snoozed alert id v1", b"standup@example.com", b"20270314T130000Z", i64(1805029200)),
)[:16]
show("calendar id", calendar)
show("record id", record)
show("snoozed alert id", snoozed)

mac_device = Device(bytes(range(0x40, 0x80)))
phone = Device(bytes(range(0x80, 0xC0)))
show("mac public", mac_device.public)
show("mac id", mac_device.id)

nonce = Rng(1).take(24)
aad = fields("daze record v1", account, record, u64(3), u32(generation))
plain = b"\x01\x01\x01" + struct.pack(">H", 6) + b"rule-1" + b"body"
show("sealed record", b"\x01" + u32(generation) + nonce + xchacha(plain, aad, nonce, record_key))

tlv = lambda tag, value: bytes([tag]) + struct.pack(">H", len(value)) + value
content = (
    b"\x01"
    + tlv(1, "Café ☕".encode())
    + tlv(2, b"Room 4")
    + tlv(3, i64(1805029200) + i64(1805031000))
    + tlv(5, b"google:me@example.com")
    + tlv(6, b"standup@example.com")
    + tlv(7, b"20270314T130000Z")
    + tlv(8, b"\x01" + u32(10))
)
with_call = content + tlv(9, b"https://meet.google.com/abc-defg-hij")
nonce = Rng(2).take(24)
aad = fields("daze alert v1", account, calendar, snoozed, u64(9), u32(generation))
for name, content in (("sealed alert", content), ("sealed alert with a call", with_call)):
    plain = (struct.pack(">H", len(content)) + content).ljust(512, b"\0")
    show(name, b"\x01" + u32(generation) + nonce + xchacha(plain, aad, nonce, alert_key))

host, when, request_nonce = b"alerts.example.com", i64(1805029200), bytes(range(16))
message = fields(
    "daze request v1", host, b"POST", b"/v1/records?x=1", mac_device.id, when, request_nonce,
    hashlib.sha256(b'{"a":1}').digest(),
)
show("request signature", mac_device.ed.sign(message))

recovery = Rng(3).take(20)
checksum = hashlib.sha256(fields("daze recovery checksum v1", recovery)).digest()
text = base32(recovery) + base32(checksum)[:4]
show("recovery text", "-".join(text[i : i + 4] for i in range(0, 36, 4)))


def recovery_parts(key):
    login = Ed25519PrivateKey.from_private_bytes(hkdf(key, "daze recovery login key v1"))
    sealing = X25519PrivateKey.from_private_bytes(hkdf(key, "daze recovery sealing key v1"))
    public = [part.public_key().public_bytes_raw() for part in (login, sealing)]
    return login, *public, hkdf(key, "daze recovery psk v1")


login, login_public, sealing_public, psk = recovery_parts(recovery)
show("recovery login key", login_public)
show(
    "recovery login signature",
    login.sign(fields("daze recovery login v1", host, mac_device.id, when, request_nonce)),
)


class Roster:
    def __init__(self):
        self.count, self.head, self.body = 0, bytes(32), b""

    def push(self, signer, tag, value):
        message = fields(
            "daze roster entry v1", account, u64(self.count), self.head, when, signer.id,
            bytes([tag]), value,
        )
        signature = signer.ed.sign(message)
        self.head = hashlib.sha256(fields("daze roster hash v1", message, signature)).digest()
        self.count += 1
        length = struct.pack(">H", len(value))
        self.body += when + signer.id + bytes([tag]) + length + value + signature

    def pin(self):
        return u64(self.count - 1) + self.head


roster = Roster()
roster.push(mac_device, 1, mac_device.public + login_public + sealing_public + psk)
new_pin = roster.pin()
roster.push(mac_device, 2, phone.public)
phone_pin = roster.pin()
info = fields("daze recovery account key v1", account, u32(generation), login_public, sealing_public)
enc, sealed = hpke_seal(sealing_public, info, account_key + new_pin, Rng(4), psk, b"daze recovery psk v1")
show("wrapped account key", b"\x01" + u32(generation) + enc + sealed)


def grant(purpose, context, key, gen, sender, recipient, rng, psk=b"", psk_id=b""):
    info = fields(
        "daze account key v1", purpose, context, account, u32(gen), sender.public, recipient.public
    )
    enc, sealed = hpke_seal(recipient.sealing, info, key, rng, psk, psk_id)
    signature = sender.ed.sign(fields("daze account key signature v1", info, enc, sealed))
    return b"\x01" + u32(gen) + sender.id + enc + sealed + signature


rotated = Rng(5).take(32)
tablet = Device(bytes(range(0xC0, 0x100)))
roster.push(mac_device, 2, tablet.public)
roster.push(mac_device, 3, tablet.id)
roster_record = b"\x01" + struct.pack(">H", roster.count) + roster.body
show("roster record sha256", hashlib.sha256(roster_record).digest())
show("roster pin", roster.pin())
rng = Rng(6)
rng.take(32)  # The Mac's own copy comes first.
show(
    "rotated key for phone",
    grant(b"\x02", b"", rotated + roster.pin(), generation + 1, mac_device, phone, rng),
)

# The Mac repairs the roster of an account with only the phone besides, and removes the phone.
repaired = Roster()
repaired.push(mac_device, 1, mac_device.public + login_public + sealing_public + psk)
repaired.push(mac_device, 2, phone.public)
repaired.push(mac_device, 7, b"".join(recovery_parts(Rng(9).take(20))[1:]) + phone.id)
show("repaired roster pin", repaired.pin())

# The Mac invites the phone.
rng = Rng(7)
session, secret = rng.take(16), rng.take(32)
made_at = i64(1805029200)
code = b"\x01\x02" + session + made_at + mac_device.public + secret + account
show("pairing code", "DAZE:" + base32(code))
transcript = fields("daze pairing v1", b"\x02", session, made_at, mac_device.public, account)
claim_key = hkdf(secret, "daze pairing claim key v1", session)
show("claim proof", mac(claim_key, fields("daze pairing claim v1", transcript, phone.public)))
show(
    "pairing grant",
    grant(
        b"\x01", transcript, account_key + phone_pin, generation, mac_device, phone, Rng(8),
        hkdf(secret, "daze pairing grant psk v1", session), b"daze pairing grant psk v1",
    ),
)
