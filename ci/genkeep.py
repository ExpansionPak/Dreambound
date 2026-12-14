import hashlib, json, os, sys

mode, top = sys.argv[1], sys.argv[2]
state = os.path.join(top, '.genkeep.json')


def walk():
    for d, _, files in os.walk(top):
        for f in files:
            p = os.path.join(d, f)
            if p != state and not os.path.islink(p):
                yield p


def digest(p):
    h = hashlib.blake2b(digest_size=16)
    with open(p, 'rb') as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


if mode == 'save':
    if not os.path.isdir(top):
        sys.exit(0)
    data = {p: [digest(p), os.stat(p).st_mtime_ns] for p in walk()}
    json.dump(data, open(state, 'w'))
else:
    data = json.load(open(state)) if os.path.exists(state) else {}
    kept = changed = 0
    for p in walk():
        old = data.get(p)
        if old and old[0] == digest(p):
            os.utime(p, ns=(old[1], old[1]))
            kept += 1
        else:
            changed += 1
    print(f'genkeep: {kept} unchanged, {changed} new or changed')
