"""Read the data files of an installed copy of Fish Fillets 2 (shared by the tools here).

Needs pycryptodome (pip install pycryptodome). Read-only: nothing is ever written to the game.

Every encrypted blob is  ciphertext | seed[8] | HMAC-SHA1[20]:
  key = SHA-256(password), HMAC key = key, iv = h[:16] xor h[16:] with h = SHA-256(seed),
  AES-256 in CFB-128; the plaintext starts after (p[0] & 15) + 3 filler bytes.
The passwords are not in this repository. They are strings of the game's own
Fillets2Wrapper.dll, found here by the text that precedes them; the HMAC proves the result.

Package (*.f2p): "061212\\0", u32 offset of the index, files..., encrypted index. Index entry
(recursive): name\\0, u32 subdirs, subdirs..., u32 files, files as name\\0, u32 offset, u32 size.
"""
import hashlib, hmac, os, struct, sys

try:
    from Crypto.Cipher import AES
except ImportError:
    sys.exit("pycryptodome is missing: pip install pycryptodome")

DEFAULT_GAME = r"C:\Program Files (x86)\Steam\steamapps\common\Fish Fillets 2"

_ANCHORS = {
    "index": b"061212\0\0",                     # package index
    "file": b"e writing data to the packet.\0",  # files in a package
    "stats": b"\0.check\0\0",                    # Profiles/*/stats*.bin
}


class Game:
    def __init__(self, root=DEFAULT_GAME):
        self.root = root
        dll = os.path.join(root, "Fillets2Wrapper.dll")
        if not os.path.isfile(dll):
            sys.exit(f"No Fish Fillets 2 in {root}\n"
                     "Install the game from Steam, or pass the path of its folder.")
        data = open(dll, "rb").read()
        self.keys = {}
        for name, anchor in _ANCHORS.items():
            # An anchor can occur more than once; every following string is a candidate.
            found, at = [], data.find(anchor)
            while at >= 0:
                start = at + len(anchor)
                found.append(data[start:data.index(b"\0", start)])
                at = data.find(anchor, at + 1)
            self.keys[name] = found

    def decrypt(self, blob, key_name):
        for password in self.keys[key_name]:
            plain = _decrypt(blob, password)
            if plain is not None:
                return plain
        raise ValueError(f"cannot decrypt ({key_name}): unknown game version or damaged file")

    def package(self, rel):
        """{path inside the package: bytes} of e.g. 'Rooms/Rooms.f2p'"""
        data = open(os.path.join(self.root, rel), "rb").read()
        if data[:7] != b"061212\0":
            raise ValueError(f"{rel}: not a package")
        ix = self.decrypt(data[struct.unpack_from("<I", data, 7)[0]:], "index")
        out, pos = {}, 0

        def cstr():
            nonlocal pos
            end = ix.index(b"\0", pos)
            s, pos = ix[pos:end].decode("cp1250"), end + 1
            return s

        def u32():
            nonlocal pos
            pos += 4
            return struct.unpack_from("<I", ix, pos - 4)[0]

        def directory(prefix):
            path = prefix + cstr() + "/"
            for _ in range(u32()):
                directory(path)
            for _ in range(u32()):
                name, offset, size = cstr(), u32(), u32()
                out[path + name] = self.decrypt(data[offset:offset + size], "file")

        directory("")
        if pos != len(ix):
            raise ValueError(f"{rel}: index not read to the end")
        return out


def _decrypt(blob, password):
    key = hashlib.sha256(password).digest()
    if len(blob) < 46 or hmac.new(key, blob[:-20], hashlib.sha1).digest() != blob[-20:]:
        return None
    body, h = blob[:-28], hashlib.sha256(blob[-28:-20]).digest()
    iv = bytes(a ^ b for a, b in zip(h[:16], h[16:]))
    pad = bytes(-len(body) % 16)
    plain = AES.new(key, AES.MODE_CFB, iv=iv, segment_size=128).decrypt(body + pad)[:len(body)]
    return plain[(plain[0] & 15) + 3:]


def parse_blocks(text):
    """Room file -> nested list of (header, block): block is None for a plain line."""
    lines = [l.strip() for l in text.split("\n")]

    def block(i):
        out = []
        while i < len(lines):
            s = lines[i]
            if s == "}":
                return out, i + 1
            if s == "{":
                inner, i = block(i + 1)
                out.append(("", inner))
            elif i + 1 < len(lines) and lines[i + 1] == "{" and s:
                inner, i = block(i + 2)
                out.append((s, inner))
            else:
                if s:
                    out.append((s, None))
                i += 1
        return out, i

    return block(1)[0]          # line 0 is the version


def fields(block):
    """'type name value' lines of a block -> {name: value} (a later line wins)"""
    out = {}
    for line, inner in block:
        if inner is None:
            p = line.split(" ", 2)
            out[p[1] if len(p) > 1 else p[0]] = p[2] if len(p) > 2 else ""
    return out


def blocks(block, cls):
    return [b for head, b in block if b is not None and head.split(" ")[0] == cls]
