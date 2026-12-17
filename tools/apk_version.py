#!/usr/bin/env python3
"""Writes the app's version into an APK's AndroidManifest.xml (`versionName`, `versionCode`).

The APK is built by patching a base APK's native library, so its manifest keeps whatever version the base had. This
sets both attributes without recompiling Android resources (pure binary-XML string pool edit).
Usage: apk_version.py <app.apk> <versionName> <versionCode>
"""
import struct
import sys
import zipfile


def read_pool(data, off):
    ctype, hsz, csz = struct.unpack_from('<HHI', data, off)
    cnt, style_cnt, flags, strings_start, styles_start = struct.unpack_from('<IIIII', data, off + 8)
    offsets = list(struct.unpack_from('<%dI' % cnt, data, off + hsz))
    assert not flags & 0x100, 'UTF-16 pool expected'
    strings = []
    for o in offsets:
        p = off + strings_start + o
        l = struct.unpack_from('<H', data, p)[0]
        p += 2
        if l & 0x8000:
            l = ((l & 0x7fff) << 16) | struct.unpack_from('<H', data, p)[0]
            p += 2
        strings.append(data[p:p + l * 2].decode('utf-16-le'))
    return dict(csz=csz, strings=strings)


def write_pool(strings):
    offsets = []
    body = bytearray()
    for s in strings:
        u = s.encode('utf-16-le')
        offsets.append(len(body))
        ent = struct.pack('<H', len(u) // 2) + u + b'\0\0'
        if len(ent) % 4:
            ent += b'\0\0'
        body += ent
    hsz = 28
    strings_start = hsz + 4 * len(strings)
    size = strings_start + len(body)
    out = bytearray()
    out += struct.pack('<HHI', 0x0001, hsz, size)
    out += struct.pack('<IIIII', len(strings), 0, 0, strings_start, 0)
    for o in offsets:
        out += struct.pack('<I', o)
    out += body
    return bytes(out)


def patch(data, version, code):
    total = struct.unpack_from('<I', data, 4)[0]
    assert struct.unpack_from('<H', data, 0)[0] == 3
    sp = read_pool(data, 8)
    strings = list(sp['strings'])
    data = bytearray(data)
    pool_end = 8 + sp['csz']
    off = pool_end
    seen_name = seen_code = False
    while off < total:
        ctype, hsz, csz = struct.unpack_from('<HHI', data, off)
        if ctype == 0x0102:
            ns, name = struct.unpack_from('<II', data, off + 16)
            if name < len(strings) and strings[name] == 'manifest':
                ast, asz, ac = struct.unpack_from('<HHH', data, off + 24)
                for i in range(ac):
                    a = off + 16 + ast + i * asz
                    ans, aname, raw, size, res0, dtype, dval = struct.unpack_from('<IIIHBBI', data, a)
                    if aname < len(strings) and strings[aname] == 'versionName':
                        if dtype != 0x03:
                            raise SystemExit(f'versionName is not a string: {dtype}')
                        idx = dval if raw == 0xFFFFFFFF else raw
                        while len(strings) <= idx:
                            strings.append('')
                        strings[idx] = version
                        seen_name = True
                    elif aname < len(strings) and strings[aname] == 'versionCode':
                        struct.pack_into('<I', data, a + 16, code)
                        seen_code = True
                break
        off += csz
    assert seen_name and seen_code, 'version attributes not found'
    newpool = write_pool(strings)
    delta = len(newpool) - sp['csz']
    out = bytearray()
    out += struct.pack('<HHI', 3, 8, total + delta)
    out += newpool
    out += data[pool_end:total]
    return bytes(out)


def main():
    apk, version, code = sys.argv[1], sys.argv[2], int(sys.argv[3])
    with zipfile.ZipFile(apk) as zin:
        entries = zin.infolist()
        infos = []
        for info in entries:
            buf = zin.read(info.filename)
            if info.filename == 'AndroidManifest.xml':
                buf = patch(buf, version, code)
            infos.append((info, buf))
        path = apk + '.new'
        with zipfile.ZipFile(path, 'w') as zout:
            for info, buf in infos:
                new = zipfile.ZipInfo(info.filename, date_time=info.date_time)
                new.compress_type = info.compress_type
                new.external_attr = info.external_attr
                new.internal_attr = info.internal_attr
                new.create_system = info.create_system
                new.flag_bits = info.flag_bits
                zout.writestr(new, buf)
    import os
    os.replace(path, apk)
    print(f'apk_version: {version} ({code}) -> {apk}')


if __name__ == '__main__':
    main()
