#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# crediar's metafortress patch
# usage: metafortress.py <main.dol> <out.dol> [GAMEID]
import re, struct, sys, os, hashlib

src, dst = sys.argv[1], sys.argv[2]
gid = sys.argv[3] if len(sys.argv) > 3 else 'SUKE01'
inc = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gxkirby.inc')).read()
def table(name):
    body = re.search(r'const std::uint32_t ' + name + r'\[\] = \{(.*?)\};', inc, re.S).group(1)
    return [int(x, 16) for x in re.findall(r'0x([0-9A-Fa-f]{8})u', body)]
values = table('kKirbyValues'); entries = table('kKirby' + gid)

d = bytearray(open(src, 'rb').read())
off = struct.unpack('>18I', d[0:72]); addr = struct.unpack('>18I', d[72:144]); size = struct.unpack('>18I', d[144:216])
def file_off(a):
    for i in range(18):
        if size[i] and addr[i] <= a < addr[i] + size[i]: return off[i] + a - addr[i], i < 7
    return None, False
done = missing = notext = 0
for e in entries:
    a = 0x80000000 | (e & 0xFFFFFF); fo, text = file_off(a)
    if fo is None: missing += 1; continue
    notext += not text
    d[fo:fo + 4] = struct.pack('>I', values[e >> 24]); done += 1

# dead lr hops: bl -> b
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from find_functions import load_dol_bytes, Code, branch, is_hop, lr_used_as_data
def follows_to_mflr(code, a, t, depth=0):
    if depth > 4 or not (a + 4 < t <= a + 4 + 0x400): return False
    p = t; seen = set()
    while len(seen) < 48 and p not in seen:
        seen.add(p); x = code.w(p)
        if x is None or (x >> 16) == 0x9421: return False
        if (x & 0xFC1FFFFF) == 0x7C0802A6: return ((x >> 21) & 31) != 0 and lr_used_as_data(code, p, (x >> 21) & 31)
        k, tt = branch(p, x)
        if k == 'bl': return follows_to_mflr(code, p, tt, depth + 1)
        if k == 'b': p = tt; continue
        if k in ('bc', None): p += 4; continue
        return False
    return False
orig = Code(load_dol_bytes(open(src, 'rb').read())[0]); new = Code(load_dol_bytes(bytes(d))[0])
rewired = []
for a, w in orig.words.items():
    k, t = branch(a, w)
    if k == 'bl' and follows_to_mflr(orig, a, t) and not is_hop(new, a, t) and not follows_to_mflr(new, a, t):
        fo, _ = file_off(a); d[fo:fo + 4] = struct.pack('>I', w & ~1); rewired.append(a)
open(dst, 'wb').write(d)
print('dead-lr hops rewired to b:', ' '.join(f'{a:#x}' for a in rewired) or 'none')
print(f'{gid}: {done} words patched, {missing} outside dol, {notext} outside text  sha256 {hashlib.sha256(d).hexdigest()}')
