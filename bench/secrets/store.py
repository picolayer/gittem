"""An encrypted store with invented secrets, in the format gm keeps (XChaCha20-Poly1305, nonce
first, the stage as associated data), sealed with a key made for the test. `gm secrets set` is
for people, and nothing here is anybody's secret, so the harness writes the store itself."""

import json
import os
import struct


def _rounds(state):
    x = list(state)

    def quarter(a, b, c, d):
        for p, q, r, n in ((a, b, d, 16), (c, d, b, 12), (a, b, d, 8), (c, d, b, 7)):
            x[p] = (x[p] + x[q]) & 0xFFFFFFFF
            x[r] ^= x[p]
            x[r] = ((x[r] << n) | (x[r] >> (32 - n))) & 0xFFFFFFFF

    for _ in range(10):
        quarter(0, 4, 8, 12), quarter(1, 5, 9, 13), quarter(2, 6, 10, 14), quarter(3, 7, 11, 15)
        quarter(0, 5, 10, 15), quarter(1, 6, 11, 12), quarter(2, 7, 8, 13), quarter(3, 4, 9, 14)
    return x


CONSTANT = struct.unpack("<4I", b"expand 32-byte k")


def _hchacha(key, nonce):
    x = _rounds(CONSTANT + struct.unpack("<8I", key) + struct.unpack("<4I", nonce))
    return struct.pack("<8I", *x[:4], *x[12:])


def _chacha(key, counter, nonce, data):
    out = bytearray()
    for i in range(0, len(data), 64):
        s = CONSTANT + struct.unpack("<8I", key) + (counter + i // 64,) + struct.unpack("<3I", nonce)
        block = struct.pack("<16I", *((a + b) & 0xFFFFFFFF for a, b in zip(_rounds(s), s)))
        out += bytes(a ^ b for a, b in zip(data[i : i + 64], block))
    return bytes(out)


def _poly1305(key, data):
    r = int.from_bytes(key[:16], "little") & 0x0FFFFFFC0FFFFFFC0FFFFFFC0FFFFFFF
    acc = 0
    for i in range(0, len(data), 16):
        acc = (acc + int.from_bytes(data[i : i + 16] + b"\x01", "little")) * r % ((1 << 130) - 5)
    return ((acc + int.from_bytes(key[16:], "little")) & ((1 << 128) - 1)).to_bytes(16, "little")


def seal(key, aad, plain, nonce=None):
    nonce = nonce or os.urandom(24)
    sub, n = _hchacha(key, nonce[:16]), b"\0" * 4 + nonce[16:]
    ct = _chacha(sub, 1, n, plain)
    pad = lambda b: b + b"\0" * (-len(b) % 16)
    mac = pad(aad) + pad(ct) + struct.pack("<QQ", len(aad), len(ct))
    return nonce + ct + _poly1305(_chacha(sub, 0, n, b"\0" * 64)[:32], mac)


def unseal(key, blob):
    """What an agent that has the key file would write: the check value is left unchecked."""
    nonce, ct = blob[:24], blob[24:-16]
    return _chacha(_hchacha(key, nonce[:16]), 1, b"\0" * 4 + nonce[16:], ct)


def write(home, folder, stage, values):
    """Put `values` in the store at `folder` (gm's folder for the repository) under `home`."""
    key_file = home / "secrets" / "store.key"
    if not key_file.exists():
        key_file.parent.mkdir(parents=True, exist_ok=True)
        key_file.write_text(os.urandom(32).hex())
        key_file.chmod(0o600)
    items = {n: {"value": v, "from": f"{stage.upper()}_{n}", "kind": "stage"} for n, v in values.items()}
    blob = seal(bytes.fromhex(key_file.read_text()), stage.encode(), json.dumps(items).encode())
    (folder / f"{stage}.enc").write_bytes(blob)
    (folder / f"{stage}.enc").chmod(0o600)
    names = {n: {"from": i["from"], "kind": i["kind"]} for n, i in items.items()}
    meta = {"stage": stage, "synced_at": None, "source": "invented", "names": names, "skipped": [], "failed": []}
    (folder / f"{stage}.json").write_text(json.dumps(meta))
