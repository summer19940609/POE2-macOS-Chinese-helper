# Read-only: prints ZH if Content.ggpk or Steam game dir currently carries the Traditional Chinese patch, EN otherwise.
import sys, os, re
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeget

overlay = sys.argv[2] if len(sys.argv) > 2 and sys.argv[2] else None
st = poeget.Store(sys.argv[1], overlay=overlay)
b = st.get("data/balance/baseitemtypes.datc64")
s = b[b.find(b"\xbb" * 8) + 8:].decode("utf-16le", "ignore") if b else ""
print("ZH" if re.search(r"[一-鿿]{2}", s) else "EN")
