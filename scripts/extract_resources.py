#!/usr/bin/env python3
"""Extract data from ILSpy's resx output; never deserialize .NET objects or run NSUI."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import xml.etree.ElementTree as ET

p = argparse.ArgumentParser()
p.add_argument('resx', type=Path)
p.add_argument('output', type=Path)
a = p.parse_args()
a.output.mkdir(parents=True, exist_ok=True)
manifest = []
for d in ET.parse(a.resx).findall('data'):
    name = d.attrib['name']
    if not name.replace('_', '').isalnum():
        continue
    value = d.findtext('value') or ''
    kind = d.get('type', '')
    if kind.startswith('System.Byte[]'):
        if name.startswith(('tool_', 'dll_')) or name in ('bgb',):
            continue
        data = base64.b64decode(value)
        ext = '.cia' if name.startswith('base_cia_') else '.bin'
    elif not kind and not d.get('mimetype'):
        data = value.encode('utf-8')
        ext = '.txt'
    elif d.get('mimetype') == 'application/x-microsoft.net.object.binary.base64':
        raw = base64.b64decode(value)
        start = raw.find(b'\x89PNG\r\n\x1a\n')
        end = raw.find(b'IEND\xaeB`\x82', start)
        if start < 0 or end < 0:
            continue
        data, ext = raw[start:end+8], '.png'
    else:
        continue
    filename = name + ext
    (a.output / filename).write_bytes(data)
    manifest.append({'name': name, 'file': filename, 'size': len(data),
                     'sha256': hashlib.sha256(data).hexdigest()})
(a.output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
print(f'Extracted {len(manifest)} data resources ({sum(r["size"] for r in manifest):,} bytes).')
