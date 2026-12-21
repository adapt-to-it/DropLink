#!/usr/bin/env python3
"""Dizionari delle lingue dell'app desktop.

Chiavi = testo italiano, come nei cataloghi .xcstrings. Per ogni lingua vince i18n/extra.json, poi il
catalogo iOS. Restano solo le chiavi che compaiono nei sorgenti (ui/ e src-tauri/src/).
Scrive ui/i18n/<lingua>.json. I testi di sistema (Info.plist) si modificano in src-tauri/bundle/macos/lproj/.

    python3 desktop/scripts/i18n.py
"""
import glob
import json
import os

ROOT = os.path.join(os.path.dirname(__file__), '..', '..')
TAURI = os.path.join(ROOT, 'desktop')
LANGS = ['en', 'de', 'fr', 'es', 'ru', 'el', 'ar', 'zh-Hans']  # 'it' è la lingua delle chiavi


def strings(path):
    return json.load(open(os.path.join(ROOT, path), encoding='utf-8'))['strings']


def value(unit):
    """stringUnit -> testo; variazioni plurali -> {categoria: testo}."""
    if 'stringUnit' in unit:
        return unit['stringUnit']['value']
    plural = unit.get('variations', {}).get('plural')
    return {k: v['stringUnit']['value'] for k, v in plural.items()} if plural else None


def main():
    ios = strings('ios/Resources/Localizable.xcstrings')
    extra = json.load(open(os.path.join(TAURI, 'i18n', 'extra.json'), encoding='utf-8'))
    files = glob.glob(os.path.join(TAURI, 'ui', '*.*')) + glob.glob(os.path.join(TAURI, 'src-tauri', 'src', '**', '*.rs'), recursive=True)
    src = ''.join(open(f, encoding='utf-8').read() for f in files
                  if f.endswith(('.js', '.html', '.rs')) and not f.endswith('i18n.js')).replace("\\'", "'")  # 'un\'altra' nei JS
    keys = set(ios) | set(extra)
    used = sorted(k for k in keys if k in src)

    os.makedirs(os.path.join(TAURI, 'ui', 'i18n'), exist_ok=True)
    for lang in LANGS:
        out = {}
        for k in used:
            v = extra.get(k, {}).get(lang)
            if v is None and lang in ios.get(k, {}).get('localizations', {}):
                v = value(ios[k]['localizations'][lang])
            if v is not None and v != k:
                out[k] = v
        with open(os.path.join(TAURI, 'ui', 'i18n', lang + '.json'), 'w', encoding='utf-8') as f:
            json.dump(out, f, ensure_ascii=False, indent=0, sort_keys=True)
        print(lang, len(out), 'di', len(used))


if __name__ == '__main__':
    main()
