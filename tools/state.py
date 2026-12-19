# Read-only: prints ZHS (Simplified Chinese), ZH (Traditional Chinese), or EN for Content.ggpk or Steam game dir.
import sys, os, re
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeget

overlay = sys.argv[2] if len(sys.argv) > 2 and sys.argv[2] else None
st = poeget.Store(sys.argv[1], overlay=overlay)
b = st.get("data/balance/baseitemtypes.datc64")
s = b[b.find(b"\xbb" * 8) + 8:].decode("utf-16le", "ignore") if b else ""
if not re.search(r"[一-鿿]{2}", s):
    print("EN")
else:
    ui = st.get("metadata/ui/uisettings.xml")
    ui_txt = ui.decode("utf-16le", "ignore") if ui else ""
    if 'typeface="Noto Sans SC"' in ui_txt and "<Font " in ui_txt and 'id="NotoSansSC"' in ui_txt:
        print("ZHS")
    else:
        print("ZH")
