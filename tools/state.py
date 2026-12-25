# Read-only: prints ZHS (Simplified Chinese), ZH (Traditional Chinese), or EN for Content.ggpk or Steam game dir.
import os
import re
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeget
import poeidx

BASE_ITEMS = "data/balance/baseitemtypes.datc64"
UI_SETTINGS = "metadata/ui/uisettings.xml"


def _fast_lookup_files(idx, target_hashes):
    """Find a handful of 64-bit path hashes in decompressed _.index.bin without
    building the 4.9M-entry dict or decoding the path directory (~140x faster)."""
    if len(idx) < 8:
        return None
    p = 0
    bcnt = struct.unpack_from("<I", idx, p)[0]
    p += 4
    b_spans = []
    for _ in range(bcnt):
        if p + 4 > len(idx):
            return None
        nl = struct.unpack_from("<I", idx, p)[0]
        p += 4
        end = p + nl
        if end + 4 > len(idx):
            return None
        b_spans.append((p, end))
        p = end + 4
    if p + 4 > len(idx):
        return None
    fcnt = struct.unpack_from("<I", idx, p)[0]
    p += 4
    fstart = p
    fend = fstart + fcnt * 20
    if fend > len(idx):
        return None

    found = {}
    for h in target_hashes:
        needle = struct.pack("<Q", h)
        pos = fstart
        while pos < fend:
            hit = idx.find(needle, pos, fend)
            if hit < 0:
                break
            if (hit - fstart) % 20 == 0:
                _, bi, off, sz = struct.unpack_from("<QIII", idx, hit)
                if bi < bcnt:
                    ns, ne = b_spans[bi]
                    found[h] = (idx[ns:ne].decode("utf-8", "replace"), off, sz)
                break
            pos = hit + 1
    return found


def _read_two(target, overlay=None):
    arc = poeidx.open_archive(target, overlay=overlay)
    idx = poeidx.decompress_bundle(arc.read_file("Bundles2/_.index.bin"))
    h_base = poeget.murmur64a(BASE_ITEMS.encode())
    h_ui = poeget.murmur64a(UI_SETTINGS.encode())
    found = _fast_lookup_files(idx, (h_base, h_ui))
    if found is None:
        st = poeget.Store(target, overlay=overlay)
        return st.get(BASE_ITEMS), st.get(UI_SETTINGS)

    cache = {}

    def fetch(h):
        entry = found.get(h)
        if entry is None:
            return None
        name, off, sz = entry
        buf = cache.get(name)
        if buf is None:
            rel = "Bundles2/" + name + ".bundle.bin"
            if arc.find(rel) is None:
                return None
            buf = poeidx.decompress_bundle(arc.read_file(rel))
            cache[name] = buf
        return buf[off:off + sz]

    return fetch(h_base), fetch(h_ui)


def main():
    overlay = sys.argv[2] if len(sys.argv) > 2 and sys.argv[2] else None
    b, ui = _read_two(sys.argv[1], overlay=overlay)
    s = b[b.find(b"\xbb" * 8) + 8:].decode("utf-16le", "ignore") if b else ""
    if not re.search(r"[一-鿿]{2}", s):
        print("EN")
    else:
        ui_txt = ui.decode("utf-16le", "ignore") if ui else ""
        if 'typeface="Noto Sans SC"' in ui_txt and "<Font " in ui_txt and 'id="NotoSansSC"' in ui_txt:
            print("ZHS")
        else:
            print("ZH")


if __name__ == "__main__":
    main()
