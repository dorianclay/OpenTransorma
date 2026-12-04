# PROTOTYPE (throwaway): dumps a Library's tags to library.js for prototypes/navigation/index.html.
# Usage: python3 extract.py "<Root Folder>" library.js
import json, os, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
root = sys.argv[1]; out = sys.argv[2]
exts = {'.mp3','.m4a','.aiff','.aif','.wav','.flac','.ogg','.opus'}
files = []
for d, dirs, fs in os.walk(root):
    dirs[:] = [x for x in dirs if not x.endswith('.movpkg') and not x.startswith('.')]
    for f in fs:
        if os.path.splitext(f)[1].lower() in exts: files.append(os.path.join(d, f))
def probe(p):
    try:
        r = subprocess.run(['ffprobe','-v','quiet','-print_format','json','-show_entries','format=duration:format_tags','-show_entries','stream=codec_name,sample_rate,bits_per_raw_sample,bit_rate',p], capture_output=True, timeout=60)
        j = json.loads(r.stdout or b'{}')
    except Exception: j = {}
    fmt = j.get('format', {}); t = {k.lower(): v for k, v in (fmt.get('tags') or {}).items()}
    st = (j.get('streams') or [{}])[0]
    keep = ['title','artist','album','album_artist','genre','style','date','track','disc','compilation','tsrc','isrc','tbpm','bpm','tkey','initialkey','composer','publisher','label','grouping']
    return {'path': os.path.relpath(p, root), 'dur': round(float(fmt.get('duration') or 0)), 'codec': st.get('codec_name'), 'sr': st.get('sample_rate'),
            **{k: t[k] for k in keep if k in t}}
with ThreadPoolExecutor(12) as ex: rows = list(ex.map(probe, files))
playlists = []
for d, dirs, fs in os.walk(root):
    dirs[:] = [x for x in dirs if not x.endswith('.movpkg')]
    for f in fs:
        if f.lower().endswith(('.m3u', '.m3u8')) and '.movpkg' not in d:
            lines = [l.strip().split('#')[0] for l in open(os.path.join(d, f), errors='ignore') if l.strip() and not l.startswith('#')]
            playlists.append({'name': os.path.splitext(f)[0], 'paths': lines})
open(out, "w").write("window.LIB = " + json.dumps({"songs": rows, "playlists": playlists}) + ";")
print(len(rows), 'songs', len(playlists), 'playlists')
