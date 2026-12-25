# Read-only reader for PoE2 Content.ggpk (GGPK v4) -> Bundles2/_.index.bin -> path list.
# Opens the ggpk with "rb" only; never writes to it.
import ctypes, struct, sys, os

HERE = os.path.dirname(os.path.abspath(__file__))
lib = ctypes.CDLL(os.path.join(HERE, "..", "lib", "libooz.dylib"))
lib.ooz_decompress.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t]
lib.ooz_decompress.restype = ctypes.c_int


def decompress_bundle(raw):
    us, tp, hp = struct.unpack_from("<III", raw, 0)
    enc, _u, uns, tps, cnt, gran = struct.unpack_from("<IIQQII", raw, 12)
    sizes = struct.unpack_from("<%dI" % cnt, raw, 60)
    pos = 60 + 4 * cnt
    out = bytearray()
    for i, cs in enumerate(sizes):
        want = gran if i < cnt - 1 else uns - gran * (cnt - 1)
        buf = ctypes.create_string_buffer(want + 64)
        n = lib.ooz_decompress(bytes(raw[pos:pos + cs]), cs, buf, want)
        if n != want:
            raise RuntimeError("block %d failed: got %d want %d" % (i, n, want))
        out += buf.raw[:want]
        pos += cs
    return bytes(out)


class GGPK:
    def __init__(self, path):
        self.f = open(path, "rb")
        h = self.f.read(28)
        ln, tag, ver = struct.unpack("<I4sI", h[:12])
        assert tag == b"GGPK" and ver == 4, (tag, ver)
        self.root = struct.unpack("<Q", h[12:20])[0]

    def rec(self, o):
        f = self.f
        f.seek(o)
        l, t, nl = struct.unpack("<I4sI", f.read(12))
        cnt = struct.unpack("<I", f.read(4))[0] if t == b"PDIR" else 0
        f.read(32)
        name = f.read(nl * 4).decode("utf-32le").rstrip("\0")
        if t == b"PDIR":
            kids = [struct.unpack("<iQ", f.read(12))[1] for _ in range(cnt)]
            return t, name, kids
        return t, name, (f.tell(), o + l - f.tell())

    def find(self, path):
        o = self.root
        for part in path.split("/"):
            t, n, kids = self.rec(o)
            for k in kids:
                if self.rec(k)[1].lower() == part.lower():
                    o = k
                    break
            else:
                return None
        return self.rec(o)

    def read_file(self, path):
        t, n, (off, size) = self.find(path)
        self.f.seek(off)
        return self.f.read(size)


class LooseFS:
    """Read-only reader for Steam/Epic unpacked directory layout (Bundles2/...),
    with an optional overlay directory for staging or backup files."""
    def __init__(self, root, overlay=None):
        self.root = os.path.abspath(root)
        self.overlay = os.path.abspath(overlay) if overlay else None

    def _resolve(self, base, rel):
        p = os.path.join(base, *rel.split("/"))
        if os.path.isfile(p):
            return p
        cur = base
        for part in rel.split("/"):
            if not os.path.isdir(cur):
                return None
            low = part.lower()
            hit = None
            for name in os.listdir(cur):
                if name.lower() == low:
                    hit = os.path.join(cur, name)
                    break
            if hit is None:
                return None
            cur = hit
        return cur if os.path.isfile(cur) else None

    def resolve(self, path):
        if self.overlay:
            p = self._resolve(self.overlay, path)
            if p:
                return p
            if path.lower().startswith("bundles2/"):
                p = self._resolve(self.overlay, path[9:])
                if p:
                    return p
        return self._resolve(self.root, path)

    def find(self, path):
        p = self.resolve(path)
        if p is None:
            return None
        return b"FILE", os.path.basename(p), (0, os.path.getsize(p))

    def read_file(self, path):
        p = self.resolve(path)
        if p is None:
            raise FileNotFoundError(path)
        with open(p, "rb") as f:
            return f.read()


def open_archive(path, overlay=None):
    if os.path.isdir(path):
        return LooseFS(path, overlay=overlay)
    return GGPK(path)


def parse_index_parts(d, need_paths=True):
    p = 0
    nb = struct.unpack_from("<I", d, p)[0]; p += 4
    bundles = [None] * nb
    for i in range(nb):
        nl = struct.unpack_from("<I", d, p)[0]; p += 4
        name = d[p:p + nl].decode("utf-8", "replace"); p += nl
        bundles[i] = (name, struct.unpack_from("<I", d, p)[0]); p += 4
    nf = struct.unpack_from("<I", d, p)[0]; p += 4
    fstart = p
    fend = fstart + nf * 20
    files = {h: (bi, off, sz) for h, bi, off, sz in struct.iter_unpack("<QIII", memoryview(d)[fstart:fend])}
    p = fend
    reps_start = p
    if not need_paths:
        return bundles, files, [], reps_start
    nr = struct.unpack_from("<I", d, p)[0]; p += 4
    reps = list(struct.iter_unpack("<QIII", memoryview(d)[p:p + nr * 20]))
    p += nr * 20
    rep_data = decompress_bundle(d[p:])
    paths = []
    for h, off, sz, rsz in reps:
        seg = rep_data[off:off + sz]
        q = 0; base = False; temp = []
        while q + 4 <= len(seg):
            cmd = struct.unpack_from("<I", seg, q)[0]; q += 4
            if cmd == 0:
                base = not base
                if base:
                    temp = []
                continue
            e = seg.index(b"\0", q)
            s = seg[q:e].decode("utf-8", "replace"); q = e + 1
            if cmd - 1 < len(temp):
                s = temp[cmd - 1] + s
            (temp if base else paths).append(s)
    return bundles, files, paths, reps_start


def scan_index_paths(d, need_substrs=None):
    """Parse bundles & files via iter_unpack, and decode only rep segments matching need_substrs
    (case-insensitive ASCII bytes), avoiding decoding all 5M+ path strings (~3s faster)."""
    bundles, files, _, reps_start = parse_index_parts(d, need_paths=False)
    nr = struct.unpack_from("<I", d, reps_start)[0]
    rp = reps_start + 4
    reps = list(struct.iter_unpack("<QIII", memoryview(d)[rp:rp + nr * 20]))
    rep_data = decompress_bundle(d[rp + nr * 20:])
    subs = tuple(s.lower() for s in need_substrs) if need_substrs else None
    paths = []
    for h, off, sz, rsz in reps:
        seg = rep_data[off:off + sz]
        if subs is not None:
            sl = seg.lower()
            if not any(k in sl for k in subs):
                continue
        q = 0; base = False; temp = []
        while q + 4 <= len(seg):
            cmd = struct.unpack_from("<I", seg, q)[0]; q += 4
            if cmd == 0:
                base = not base
                if base:
                    temp = []
                continue
            e = seg.index(b"\0", q)
            s = seg[q:e].decode("utf-8", "replace"); q = e + 1
            if cmd - 1 < len(temp):
                s = temp[cmd - 1] + s
            (temp if base else paths).append(s)
    return bundles, files, paths, reps_start


def parse_index(d, need_paths=True):
    bundles, files, paths, _ = parse_index_parts(d, need_paths=need_paths)
    return bundles, files, paths


if __name__ == "__main__":
    g = open_archive(sys.argv[1])
    raw = g.read_file("Bundles2/_.index.bin")
    idx = decompress_bundle(raw)
    bundles, files, paths = parse_index(idx)
    print("bundles", len(bundles), "files", len(files), "paths", len(paths))
    out = sys.argv[2]
    with open(out, "w") as fo:
        fo.write("\n".join(paths))
    print("wrote", out)
