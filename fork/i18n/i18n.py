#!/usr/bin/env python3
"""This fork: the dashboard's translations (dashboard/static/js/fork_i18n.js).

    python3 fork/i18n/i18n.py check            what upstream added or dropped since the catalog
    python3 fork/i18n/i18n.py check --strict   also fail on untranslated strings
    python3 fork/i18n/i18n.py missing [--json] [--files a.js,b.js]   untranslated strings, by file
    python3 fork/i18n/i18n.py build            catalog sources -> dashboard/static/js/fork_i18n_<lang>.js

Catalog sources: fork/i18n/<lang>/*.json, each {"English as shown": "translation"}.
Keys follow fork_i18n.js: {0}..{9} for any text, <0>..<9> for inline elements.
A key mapped to null is not words for people (a class name, a log line):
it never shows up as untranslated.
"""

import html
import html.parser
import json
import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
I18N = os.path.join(ROOT, 'fork', 'i18n')
JS_DIR = os.path.join(ROOT, 'dashboard', 'static', 'js')
INDEX = os.path.join(ROOT, 'dashboard', 'index.html')
RUST_DIRS = [os.path.join(ROOT, 'crates', 'ratspeak-tauri', 'src')]
LANGS = ['ru']
SKIP_JS = {'emoji_data.js', 'fork_i18n.js'}
ATTRS = {'placeholder', 'title', 'aria-label', 'alt', 'data-tooltip', 'aria-roledescription', 'aria-valuetext',
         # Upstream copies these into the page as text (settings headers).
         'data-settings-title', 'data-settings-desc'}
PHRASE = {'a', 'b', 'strong', 'em', 'i', 'code', 'span', 'kbd', 'small', 'time', 'abbr', 'mark', 'u', 's',
          'sub', 'sup', 'q', 'cite', 'bdi', 'br', 'button'}
SKIP_TAGS = {'script', 'style', 'noscript', 'textarea', 'title'}
VOID = {'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'source', 'track', 'wbr'}


def norm(text):
    return ' '.join(text.split())


def renumber(text):
    """{3} and {7} -> {0} and {1}, in order of appearance."""
    seen = {}

    def sub(m):
        if m.group(1) not in seen:
            seen[m.group(1)] = len(seen)
        return '{%d}' % seen[m.group(1)]
    return re.sub(r'\{(\d+)\}', sub, text)


def has_words(text):
    stripped = re.sub(r'\{\d+\}|<\d>', ' ', text)
    return bool(re.search(r'[A-Za-z]{2,}', stripped))


# ---- HTML ------------------------------------------------------------------

class _Tree(html.parser.HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.root = {'tag': '#root', 'attrs': {}, 'children': [], 'line': 1}
        self.stack = [self.root]

    def handle_starttag(self, tag, attrs):
        node = {'tag': tag, 'attrs': dict(attrs), 'children': [], 'line': self.getpos()[0]}
        self.stack[-1]['children'].append(node)
        if tag not in VOID:
            self.stack.append(node)

    def handle_startendtag(self, tag, attrs):
        self.stack[-1]['children'].append({'tag': tag, 'attrs': dict(attrs), 'children': [], 'line': self.getpos()[0]})

    def handle_endtag(self, tag):
        for i in range(len(self.stack) - 1, 0, -1):
            if self.stack[i]['tag'] == tag:
                del self.stack[i:]
                return

    def handle_data(self, data):
        self.stack[-1]['children'].append({'text': data, 'line': self.getpos()[0]})


def html_items(source, line0=1):
    """Text, attributes and "Tap <0> to join." keys of an HTML fragment."""
    tree = _Tree()
    try:
        tree.feed(source)
        tree.close()
    except Exception:
        return []
    out = []

    def walk(node, skipped):
        tag = node.get('tag')
        attrs = node.get('attrs', {})
        if tag == 'textarea':
            # What is typed stays; its placeholder and title are words.
            if not skipped and attrs.get('translate') != 'no':
                for name, value in attrs.items():
                    if name in ATTRS and value and has_words(value):
                        out.append(('attr', renumber(norm(value)), line0 + node['line'] - 1))
            return
        if tag in SKIP_TAGS:
            return
        if attrs.get('translate') == 'no':
            skipped = True
        if not skipped:
            for name, value in attrs.items():
                if name in ATTRS and value and has_words(value):
                    out.append(('attr', renumber(norm(value)), line0 + node['line'] - 1))
            kids = node['children']
            words = [k for k in kids if 'text' in k and k['text'].strip()]
            slots = [k for k in kids if 'tag' in k and k['tag'] in PHRASE]
            if words and slots:
                parts = []
                n = 0
                for k in kids:
                    if 'text' in k:
                        parts.append(k['text'])
                    elif k['tag'] in PHRASE:
                        parts.append('<%d>' % n)
                        n += 1
                key = renumber(norm(''.join(parts)))
                if has_words(key):
                    out.append(('mixed', key, line0 + node['line'] - 1))
        for kid in node['children']:
            if 'text' in kid:
                text = renumber(norm(kid['text']))
                if not skipped and has_words(text):
                    out.append(('text', text, line0 + kid['line'] - 1))
            else:
                walk(kid, skipped)
    walk(tree.root, False)
    return out


# ---- JavaScript --------------------------------------------------------------

_PUNCT3 = ['===', '!==', '>>>', '...', '**=', '<<=', '>>=']
_PUNCT2 = ['=>', '==', '!=', '<=', '>=', '&&', '||', '??', '++', '--', '+=', '-=', '*=', '/=', '%=', '&=', '|=',
           '^=', '<<', '>>', '?.', '**']
_REGEX_AFTER = set('(,=:[!&|?{};+-*%<>~^') | {'return', 'typeof', 'case', 'do', 'else', 'in', 'of', 'new', 'delete',
                                              'void', 'throw', '=>', '==', '===', '!=', '!==', '&&', '||', '??',
                                              '+=', '-=', '<=', '>=', 'instanceof'}


def _unescape_js(body):
    def sub(m):
        e = m.group(1)
        if e[0] == 'u':
            if e[1] == '{':
                return chr(int(e[2:-1], 16))
            return chr(int(e[1:], 16))
        if e[0] == 'x':
            return chr(int(e[1:], 16))
        return {'n': '\n', 't': '\t', 'r': '', '0': '\0', 'b': '', 'f': '', 'v': ''}.get(e, e)
    return re.sub(r'\\(u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2}|.)', sub, body, flags=re.S)


def js_tokens(src):
    """Significant tokens: (kind, value, line). kind: str, tpl, num, id, p."""
    toks = []
    i, n, line = 0, len(src), 1
    while i < n:
        c = src[i]
        if c == '\n':
            line += 1
            i += 1
            continue
        if c in ' \t\r\f\v\ufeff':
            i += 1
            continue
        if src.startswith('//', i):
            j = src.find('\n', i)
            i = n if j < 0 else j
            continue
        if src.startswith('/*', i):
            j = src.find('*/', i + 2)
            j = n if j < 0 else j + 2
            line += src.count('\n', i, j)
            i = j
            continue
        if c in '\'"':
            j = i + 1
            while j < n and src[j] != c:
                if src[j] == '\\':
                    j += 1
                if j < n and src[j] == '\n':
                    break
                j += 1
            toks.append(('str', _unescape_js(src[i + 1:j]), line))
            i = j + 1
            continue
        if c == '`':
            # Template literal: ${...} parts become {k} placeholders.
            j = i + 1
            parts = []
            buf = ''
            start_line = line
            while j < n and src[j] != '`':
                if src[j] == '\\':
                    buf += src[j:j + 2]
                    j += 2
                    continue
                if src.startswith('${', j):
                    depth = 1
                    k = j + 2
                    while k < n and depth:
                        if src[k] == '{':
                            depth += 1
                        elif src[k] == '}':
                            depth -= 1
                        k += 1
                    parts.append(_unescape_js(buf))
                    parts.append(None)
                    buf = ''
                    line += src.count('\n', j, k)
                    j = k
                    continue
                if src[j] == '\n':
                    line += 1
                buf += src[j]
                j += 1
            parts.append(_unescape_js(buf))
            toks.append(('tpl', parts, start_line))
            i = j + 1
            continue
        if c.isdigit() or (c == '.' and i + 1 < n and src[i + 1].isdigit()):
            m = re.compile(r'0[xXbBoO][0-9a-fA-F_]+|\d[\d_]*\.?\d*(?:[eE][+-]?\d+)?|\.\d+').match(src, i)
            toks.append(('num', m.group(0), line))
            i = m.end()
            continue
        if c.isalpha() or c in '_$':
            m = re.compile(r'[\w$]+').match(src, i)
            toks.append(('id', m.group(0), line))
            i = m.end()
            continue
        if c == '/':
            prev = toks[-1] if toks else None
            if prev is None or (prev[0] == 'p' and prev[1] in _REGEX_AFTER and prev[1] not in (')', ']', '}')) or \
                    (prev[0] == 'id' and prev[1] in _REGEX_AFTER):
                j = i + 1
                in_class = False
                while j < n and src[j] != '\n':
                    if src[j] == '\\':
                        j += 2
                        continue
                    if src[j] == '[':
                        in_class = True
                    elif src[j] == ']':
                        in_class = False
                    elif src[j] == '/' and not in_class:
                        break
                    j += 1
                j += 1
                while j < n and src[j].isalpha():
                    j += 1
                toks.append(('re', src[i:j], line))
                i = j
                continue
        for p in _PUNCT3 + _PUNCT2:
            if src.startswith(p, i):
                toks.append(('p', p, line))
                i += len(p)
                break
        else:
            toks.append(('p', c, line))
            i += 1
    return toks


_CLOSE = {')': '(', ']': '[', '}': '{'}
_OPEN = {'(': ')', '[': ']', '{': '}'}


def _match_back(toks, j):
    close = toks[j][1]
    want = _CLOSE[close]
    depth = 0
    while j >= 0:
        if toks[j][0] == 'p':
            if toks[j][1] == close:
                depth += 1
            elif toks[j][1] == want:
                depth -= 1
                if depth == 0:
                    return j
        j -= 1
    return 0


def _match_fwd(toks, j):
    opener = toks[j][1]
    want = _OPEN[opener]
    depth = 0
    while j < len(toks):
        if toks[j][0] == 'p':
            if toks[j][1] == opener:
                depth += 1
            elif toks[j][1] == want:
                depth -= 1
                if depth == 0:
                    return j
        j += 1
    return len(toks) - 1


def _operand_back(toks, j):
    """Index where the operand ending at j starts."""
    if j < 0:
        return None
    while True:
        kind, value = toks[j][0], toks[j][1]
        if kind == 'p' and value in (')', ']'):
            j = _match_back(toks, j)
        elif kind in ('str', 'tpl', 'num', 'id', 're'):
            pass
        else:
            return None
        # Member access, calls and indexing before it.
        if j > 0 and toks[j - 1][0] == 'p' and toks[j - 1][1] in ('.', '?.'):
            j -= 2
            if j < 0:
                return 0
            continue
        if toks[j][0] == 'p' and toks[j][1] in ('(', '[') and j > 0 and \
                (toks[j - 1][0] == 'id' or (toks[j - 1][0] == 'p' and toks[j - 1][1] in (')', ']'))):
            if toks[j - 1][0] == 'id' and toks[j - 1][1] in ('return', 'typeof', 'case', 'in', 'of', 'new', 'void',
                                                             'throw', 'else', 'do', 'if', 'while', 'for', 'switch'):
                return j
            j -= 1
            continue
        while j > 0 and toks[j - 1][0] == 'p' and toks[j - 1][1] in ('!', '-', '~') and \
                (j < 2 or not (toks[j - 2][0] in ('id', 'num', 'str') or toks[j - 2][1] in (')', ']'))):
            j -= 1
        if j > 0 and toks[j - 1][0] == 'id' and toks[j - 1][1] in ('typeof', 'new', 'void'):
            j -= 1
        return j


def _operand_fwd(toks, j):
    """Index where the operand starting at j ends."""
    n = len(toks)
    while j < n and (toks[j][1] in ('!', '-', '~', '+') and toks[j][0] == 'p' or
                     toks[j][0] == 'id' and toks[j][1] in ('typeof', 'new', 'void')):
        j += 1
    if j >= n:
        return None
    kind, value = toks[j][0], toks[j][1]
    if kind == 'p' and value in ('(', '[', '{'):
        j = _match_fwd(toks, j)
    elif kind == 'id' and value == 'function':
        k = j
        while k < n and not (toks[k][0] == 'p' and toks[k][1] == '{'):
            k += 1
        j = _match_fwd(toks, k)
    elif kind not in ('str', 'tpl', 'num', 'id', 're'):
        return None
    while j + 1 < n:
        nxt = toks[j + 1]
        if nxt[0] == 'p' and nxt[1] in ('.', '?.') and j + 2 < n:
            j += 2
        elif nxt[0] == 'p' and nxt[1] in ('(', '['):
            j = _match_fwd(toks, j + 1)
        else:
            break
    return j


def js_items(src):
    toks = js_tokens(src)
    out = []
    used = set()
    n = len(toks)
    done_plus = set()

    def piece(start, end):
        if start == end and toks[start][0] == 'str':
            return toks[start][1], True
        if start == end and toks[start][0] == 'tpl':
            return '\x00'.join('{9}' if p is None else p for p in toks[start][1]).replace('\x00', ''), True
        return None, False

    for i in range(n):
        if not (toks[i][0] == 'p' and toks[i][1] == '+') or i in done_plus:
            continue
        # Binary plus only.
        if i == 0 or (toks[i - 1][0] == 'p' and toks[i - 1][1] not in (')', ']')):
            continue
        start = _operand_back(toks, i - 1)
        if start is None:
            continue
        operands = [(start, i - 1)]
        k = start - 1
        while k > 0 and toks[k][0] == 'p' and toks[k][1] == '+' and k not in done_plus:
            s = _operand_back(toks, k - 1)
            if s is None:
                break
            operands.insert(0, (s, k - 1))
            done_plus.add(k)
            k = s - 1
        k = i
        while k < n and toks[k][0] == 'p' and toks[k][1] == '+':
            done_plus.add(k)
            e = _operand_fwd(toks, k + 1)
            if e is None:
                break
            operands.append((k + 1, e))
            k = e + 1
        texts = []
        literal_words = False
        for s, e in operands:
            text, literal = piece(s, e)
            if literal:
                if has_words(text):
                    literal_words = True
                texts.append(text)
                for x in range(s, e + 1):
                    used.add(x)
            else:
                texts.append('{9}')
        if not literal_words:
            continue
        template = ''.join(texts)
        # A run of placeholders from one expression is one placeholder.
        template = re.sub(r'(\{9\})+', '{9}', template)
        counter = iter(range(100))
        template = re.sub(r'\{9\}', lambda m: '{%d}' % next(counter), template)
        out.append((template, toks[operands[0][0]][2]))
    for idx, (kind, value, line) in enumerate(toks):
        if idx in used:
            continue
        if kind == 'str':
            out.append((value, line))
        elif kind == 'tpl':
            counter = iter(range(100))
            out.append((''.join('{%d}' % next(counter) if p is None else p for p in value), line))
    items = []
    for text, line in out:
        if '<' in text and re.search(r'<[a-zA-Z/!]', text):
            items.extend(html_items(text, line))
            continue
        if human_text(text):
            items.append(('js', renumber(norm(text)), line))
    return items


_CODEISH = re.compile(r'^[\w.:#/@-]+$')


def human_text(text):
    if not has_words(text):
        return False
    bare = norm(re.sub(r'\{\d+\}', '', text))
    if re.match(r'^[a-z][\w-]*-$|^[a-z]+(-[a-z]+)+$|^\(?[a-z-]+:', bare):
        return False  # class name stems, media queries
    t = norm(text)
    if re.match(r'^(https?:|mailto:|ratspeak:|rsmap:|/|\.|#|\[|data:|blob:)', t):
        return False
    code = re.sub(r'\{\d+\}', '', t)
    if re.search(r'[{}=]|=>|\\|\$\{', code):
        return False
    # "Play over days; a move can wait a week." is prose; "color: red;" is not.
    if ';' in code and (re.search(r';\S|;$', code) or re.search(r'[\w-]+\s*:\s*[^;]*;', code)):
        return False
    if re.match(r'^[a-z][\w-]*(\s+[a-z][\w-]*)*$', t) and ('-' in t or '_' in t or ' ' not in t):
        return False  # class lists, ids, event names, keys
    if _CODEISH.match(t) and not re.match(r'^[A-Z][a-z]+$', t):
        return False
    if re.search(r'\b(px|rem|em|vh|vw|ms)\b\s*$', t) and re.match(r'^[\d.\s\w-]+$', t):
        return False
    if re.match(r'^(rgba?|hsla?|var|calc|translate|scale|rotate|url|cubic-bezier)\(', t):
        return False
    return True


# ---- Rust -----------------------------------------------------------------------

_RUST_ERR = re.compile(r'\b(bad_request|conflict|not_found|forbidden|locked|unauthorized)\(\s*(format!\(\s*)?"((?:[^"\\]|\\.)*)"', re.S)


def rust_items(src):
    out = []
    for m in _RUST_ERR.finditer(src):
        text = m.group(3)
        text = re.sub(r'\{\{', '\x01', text)
        text = re.sub(r'\}\}', '\x02', text)
        if m.group(2):
            counter = iter(range(100))
            text = re.sub(r'\{[^{}]*\}', lambda _: '{%d}' % next(counter), text)
        text = text.replace('\x01', '{').replace('\x02', '}').replace('\\"', '"').replace('\\n', ' ')
        if has_words(text):
            out.append(('rust', norm(text), src.count('\n', 0, m.start()) + 1))
    return out


# ---- sources -----------------------------------------------------------------

def sources():
    """{key: [(kind, file, line), ...]} for every string of the app."""
    found = {}

    def add(kind, key, path, line):
        found.setdefault(key, []).append((kind, os.path.relpath(path, ROOT), line))

    with open(INDEX, encoding='utf-8') as f:
        for kind, key, line in html_items(f.read()):
            add(kind, key, INDEX, line)
    for name in sorted(os.listdir(JS_DIR)):
        if not name.endswith('.js') or name in SKIP_JS or name.startswith('fork_i18n'):
            continue
        path = os.path.join(JS_DIR, name)
        with open(path, encoding='utf-8') as f:
            for kind, key, line in js_items(f.read()):
                add(kind, key, path, line)
    for base in RUST_DIRS:
        for dirpath, _, files in os.walk(base):
            for name in sorted(files):
                if name.endswith('.rs'):
                    path = os.path.join(dirpath, name)
                    with open(path, encoding='utf-8') as f:
                        for kind, key, line in rust_items(f.read()):
                            add(kind, key, path, line)
    return found


def load_catalog(lang):
    folder = os.path.join(I18N, lang)
    merged = {}
    origin = {}
    problems = []
    ignored = _IGNORED.setdefault(lang, set())
    if not os.path.isdir(folder):
        return merged, origin, problems
    for name in sorted(os.listdir(folder)):
        if not name.endswith('.json'):
            continue
        path = os.path.join(folder, name)
        with open(path, encoding='utf-8') as f:
            try:
                data = json.load(f)
            except ValueError as e:
                problems.append('%s: %s' % (name, e))
                continue
        for key, value in data.items():
            if value is None:
                ignored.add(norm(key))
                continue
            if not isinstance(value, str) or not value.strip():
                problems.append('%s: empty translation for %r' % (name, key))
                continue
            k = norm(key)
            if k in merged and merged[k] != value:
                problems.append('%s: %r is %r here but %r in %s' % (name, k, value, merged[k], origin[k]))
                continue
            ph_key = sorted(set(re.findall(r'\{(\d)\}', k)))
            ph_val = sorted(set(re.findall(r'\{(\d)(?::t|\|[^{}]*)?\}', value)))
            if not set(ph_val) <= set(ph_key):
                problems.append('%s: %r: placeholders %s in English, %s in the translation' % (name, k, ph_key, ph_val))
            if sorted(re.findall(r'<(\d)>', k)) != sorted(re.findall(r'<(\d)>', value)):
                problems.append('%s: %r: element slots differ' % (name, k))
            merged[k] = value
            origin[k] = name
    return merged, origin, problems


_IGNORED = {}


def load_ignore(lang='ru'):
    """Keys a catalog maps to null: not words for people (class names, log text)."""
    if lang not in _IGNORED:
        load_catalog(lang)
    return _IGNORED[lang]


def covered(key, kinds, catalog, ignore):
    if key in catalog or key in ignore:
        return True
    if all(k == 'mixed' for k in kinds):
        # Falls back to its parts, which are listed on their own.
        return True
    return False


def generated_path(lang):
    return os.path.join(JS_DIR, 'fork_i18n_%s.js' % lang)


def render(lang, catalog):
    # Keys mapped to null ship as "": known words that stay English, so the
    # page does not list them as missing.
    ignored = {k: '' for k in load_ignore(lang) if k not in catalog}
    body = json.dumps(dict(sorted({**ignored, **catalog}.items())), ensure_ascii=False, indent=0)
    return ('// This fork: generated by fork/i18n/i18n.py build from fork/i18n/%s/*.json. Do not edit.\n'
            'window.RS_FORK_I18N = window.RS_FORK_I18N || {};\n'
            'window.RS_FORK_I18N.%s = %s;\n'
            'if (window.RS && window.RS.i18n) window.RS.i18n._catalogLoaded(%s);\n'
            % (lang, lang, body, json.dumps(lang)))


def cmd_build():
    ok = True
    for lang in LANGS:
        catalog, _, problems = load_catalog(lang)
        for p in problems:
            print('problem:', p)
            ok = False
        with open(generated_path(lang), 'w', encoding='utf-8') as f:
            f.write(render(lang, catalog))
        print('%s: %d strings -> %s' % (lang, len(catalog), os.path.relpath(generated_path(lang), ROOT)))
    return 0 if ok else 1


def cmd_check(strict):
    found = sources()
    status = 0
    for lang in LANGS:
        catalog, origin, problems = load_catalog(lang)
        ignore = load_ignore(lang)
        for p in problems:
            print('%s problem: %s' % (lang, p))
            status = 1
        path = generated_path(lang)
        current = open(path, encoding='utf-8').read() if os.path.exists(path) else ''
        if current != render(lang, catalog):
            print('%s: %s is out of date: run python3 fork/i18n/i18n.py build' % (lang, os.path.relpath(path, ROOT)))
            status = 1
        untranslated = {k: v for k, v in found.items() if not covered(k, [x[0] for x in v], catalog, ignore)}
        runtime = {k for k, name in origin.items() if name == 'runtime.json'}
        stale = sorted(k for k in catalog if k not in found and k not in runtime)
        total = len([k for k, v in found.items() if not all(x[0] == 'mixed' for x in v) and k not in ignore])
        print('%s: %d of %d strings translated, %d untranslated, %d no longer in the app' % (
            lang, total - len(untranslated), total, len(untranslated), len(stale)))
        for k in sorted(untranslated)[:40]:
            kind, file, line = untranslated[k][0]
            print('  new  %s:%d  %r' % (file, line, k))
        if len(untranslated) > 40:
            print('  ... and %d more: python3 fork/i18n/i18n.py missing' % (len(untranslated) - 40))
        for k in stale[:40]:
            print('  gone %s  %r' % (origin[k], k))
        if strict and untranslated:
            status = 1
    return status


def cmd_missing(as_json, files):
    found = sources()
    catalog, _, _ = load_catalog(LANGS[0])
    ignore = load_ignore(LANGS[0])
    by_file = {}
    for key, places in found.items():
        if covered(key, [p[0] for p in places], catalog, ignore) and not (
                any(p[0] == 'mixed' for p in places) and key not in catalog and key not in ignore and as_json):
            continue
        kind, file, line = places[0]
        if files and os.path.basename(file) not in files:
            continue
        by_file.setdefault(file, []).append({'key': key, 'kind': kind, 'line': line,
                                             'also': len(places) - 1})
    for items in by_file.values():
        items.sort(key=lambda x: x['line'])
    if as_json:
        json.dump(by_file, sys.stdout, ensure_ascii=False, indent=1)
        print()
    else:
        for file in sorted(by_file):
            print('==', file)
            for item in by_file[file]:
                print('  %5d %-6s %s' % (item['line'], item['kind'], item['key']))
    return 0


def main(argv):
    if not argv or argv[0] in ('-h', '--help'):
        print(__doc__)
        return 0
    if argv[0] == 'build':
        return cmd_build()
    if argv[0] == 'check':
        return cmd_check('--strict' in argv)
    if argv[0] == 'missing':
        files = None
        if '--files' in argv:
            files = set(argv[argv.index('--files') + 1].split(','))
        return cmd_missing('--json' in argv, files)
    print(__doc__)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
