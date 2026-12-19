# Read-only: extract one file from Content.ggpk into memory and report on it.
import sys, os, struct, re
from collections import OrderedDict
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx

M = 0xFFFFFFFFFFFFFFFF


def murmur64a(data, seed=0x1337B33F):
    m = 0xC6A4A7935BD1E995; r = 47
    h = (seed ^ (len(data) * m)) & M
    n = len(data) // 8
    for i in range(n):
        k = struct.unpack_from("<Q", data, i * 8)[0]
        k = (k * m) & M; k ^= k >> r; k = (k * m) & M
        h ^= k; h = (h * m) & M
    tail = data[n * 8:]
    if tail:
        h ^= int.from_bytes(tail, "little"); h = (h * m) & M
    h ^= h >> r; h = (h * m) & M; h ^= h >> r
    return h


class Store:
    def __init__(self, target, overlay=None, max_cache_bytes=512 * 1024 * 1024):
        self.g = poeidx.open_archive(target, overlay=overlay)
        idx = poeidx.decompress_bundle(self.g.read_file("Bundles2/_.index.bin"))
        self.bundles, self.files, self.paths = poeidx.parse_index(idx)
        self.cache = OrderedDict()
        self._cache_bytes = 0
        self._max_cache_bytes = max_cache_bytes

    def bundle_index(self, path):
        h = murmur64a(path.lower().encode())
        entry = self.files.get(h)
        return entry[0] if entry is not None else -1

    def get(self, path):
        h = murmur64a(path.lower().encode())
        if h not in self.files:
            return None
        bi, off, sz = self.files[h]
        name = self.bundles[bi][0]
        buf = self.cache.get(name)
        if buf is not None:
            self.cache.move_to_end(name)
            return buf[off:off + sz]
        if self.g.find("Bundles2/" + name + ".bundle.bin") is None:
            return None  # bundle not stored locally (streamed on demand)
        buf = poeidx.decompress_bundle(self.g.read_file("Bundles2/" + name + ".bundle.bin"))
        self.cache[name] = buf
        self._cache_bytes += len(buf)
        while len(self.cache) > 2 and self._cache_bytes > self._max_cache_bytes:
            _, evicted = self.cache.popitem(last=False)
            self._cache_bytes -= len(evicted)
        return buf[off:off + sz]


def cjk_sample(b, n=12):
    s = b.decode("utf-16le", "ignore")
    runs = re.findall(r"[㐀-鿿＀-￯][㐀-鿿＀-￯　-〿0-9A-Za-z ]{1,20}", s)
    return len(re.findall(r"[㐀-鿿]", s)), runs[:n]


if __name__ == "__main__":
    st = Store(sys.argv[1])
    for p in sys.argv[2:]:
        b = st.get(p)
        if b is None:
            print(p, "-> NOT FOUND"); continue
        cnt, runs = cjk_sample(b)
        print(p, "-> %d bytes, %d CJK chars" % (len(b), cnt), runs)
