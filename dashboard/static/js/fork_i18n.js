// This fork: the dashboard in another language (Russian for now) without
// changing upstream's files. Upstream writes its words in English, inline;
// this module watches the page and swaps every English text node and text
// attribute it knows for the chosen language, using a catalog keyed by the
// English as shown (fork/i18n/, built into fork_i18n_<lang>.js). Words it
// does not know stay English. Messages, names and other things people
// wrote are never translated (SKIP below).
//
// Catalog keys:
//   "Settings"                      a whole text node or attribute
//   "Purged {0} unverified blocks." {0}..{9} match any text; the value may
//                                   use {0}, {0:t} (the text translated too)
//                                   and {0|one|few|many} (Russian plural of
//                                   the number in {0})
//   "Tap <0> to join."              an element's own text around its inline
//                                   children (<0> = first inline child, whose
//                                   own text is translated by itself); the
//                                   value may reorder the <n>
//
// Settings › Appearance › Language: System, English or Russian, kept in
// localStorage so the first paint is already in the language. The choice
// also reaches the native side (notifications, Android channels) through
// `set_ui_language` and RatspeakAndroid.setUiLanguage.
(function() {
    'use strict';
    window.RS = window.RS || {};

    var STORE_KEY = 'ratspeak.fork.language';
    var CATALOGS = window.RS_FORK_I18N || {};
    var LANGUAGES = ['en', 'ru'];
    var ATTRS = ['placeholder', 'title', 'aria-label', 'alt', 'data-tooltip', 'aria-roledescription', 'aria-valuetext'];
    // What people wrote: message bodies, channel messages, quoted previews,
    // and anything marked translate="no" or editable. .msg-meta (time and
    // delivery mark) sits inside .msg-text and is ours again.
    var SKIP = '[translate="no"],[contenteditable=""],[contenteditable="true"],.msg-text,.ch-msg-text,.msg-subject,.msg-quote>b,.msg-quote>span,.md';
    var ALLOW = '.msg-meta';
    var SKIP_TAGS = { SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEMPLATE: 1, TEXTAREA: 1, TITLE: 1, INPUT: 1, SELECT: 0 };
    // Fields: what is typed stays as it is, their placeholder and title are translated.
    var FIELDS = { INPUT: 1, TEXTAREA: 1 };
    var PHRASE = { A: 1, B: 1, STRONG: 1, EM: 1, I: 1, CODE: 1, SPAN: 1, KBD: 1, SMALL: 1, TIME: 1, ABBR: 1, MARK: 1, U: 1, S: 1, SUB: 1, SUP: 1, Q: 1, CITE: 1, BDI: 1, BR: 1, BUTTON: 1 };
    var MISSING_CAP = 4000;

    var _lang = 'en';
    var _catalog = null;
    var _exact = null;
    var _quiet = new Set();
    var _templates = [];
    var _cache = new Map();
    var _texts = new WeakMap();   // text node -> {orig, out}
    var _attrs = new WeakMap();   // element -> {attr: {orig, out}}
    var _mixed = new WeakMap();   // element -> {nodes: original child list, out: our child list}
    var _ours = new WeakSet();    // text nodes we created while rebuilding an element
    var _missing = new Map();
    var _observer = null;
    var _plural = null;
    var _pluralLang = 'ru';

    // ---- language choice -------------------------------------------------

    function _storage() {
        try { return window.localStorage; } catch (_) { return null; }
    }

    function preference() {
        var store = _storage();
        var value = store ? store.getItem(STORE_KEY) : null;
        return value === 'en' || value === 'ru' ? value : 'system';
    }

    function systemLanguage() {
        var nav = window.navigator || {};
        var list = (nav.languages && nav.languages.length) ? nav.languages : [nav.language || 'en'];
        for (var i = 0; i < list.length; i++) {
            var code = String(list[i] || '').toLowerCase().slice(0, 2);
            if (code === 'en') return 'en';
            if (LANGUAGES.indexOf(code) !== -1 && CATALOGS[code]) return code;
        }
        return 'en';
    }

    function _resolve(pref) {
        if (pref === 'system') return systemLanguage();
        return pref === 'en' || CATALOGS[pref] ? pref : 'en';
    }

    // ---- catalog ---------------------------------------------------------

    function _norm(text) {
        return String(text).replace(/\s+/g, ' ').trim();
    }

    function _escapeRe(text) {
        return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    }

    function _compile(catalog, lang) {
        _pluralLang = lang || 'ru';
        _plural = null;
        _exact = new Map();
        _quiet = new Set();
        _templates = [];
        _cache = new Map();
        Object.keys(catalog || {}).forEach(function(key) {
            var value = catalog[key];
            var norm = _norm(key);
            // "" (null in the catalog) or the same word: it stays English.
            if (value === '' || value === key) { _quiet.add(norm); return; }
            if (typeof value !== 'string') return;
            if (!/\{\d\}/.test(norm)) {
                _exact.set(norm, value);
                return;
            }
            var order = [];
            var literal = 0;
            var source = norm.split(/(\{\d\})/).map(function(part) {
                var m = /^\{(\d)\}$/.exec(part);
                if (!m) {
                    literal += part.length;
                    return _escapeRe(part);
                }
                order.push(+m[1]);
                // May be empty: upstream adds optional tails ("s", " · 3").
                return '(.*?)';
            }).join('');
            _templates.push({ re: new RegExp('^' + source + '$'), order: order, value: value, literal: literal });
        });
        // The most specific template first: more literal text wins.
        _templates.sort(function(a, b) { return b.literal - a.literal; });
    }

    function _pluralForm(count, forms) {
        if (!_plural && typeof Intl !== 'undefined' && Intl.PluralRules) {
            try { _plural = new Intl.PluralRules(_pluralLang); } catch (_) { _plural = null; }
        }
        var n = Math.abs(count);
        var rule = _plural ? _plural.select(n) : (n === 1 ? 'one' : 'other');
        if (forms.length === 1) return forms[0];
        if (forms.length === 2) return rule === 'one' ? forms[0] : forms[1];
        if (rule === 'one') return forms[0];
        if (rule === 'few') return forms[1];
        if (rule === 'many') return forms[2];
        return forms[forms.length > 3 ? 3 : 1];
    }

    function _fill(value, captures) {
        return value.replace(/\{(\d)(?::t|\|([^{}]*))?\}/g, function(whole, index, forms) {
            var capture = captures[+index];
            if (capture == null) return whole;
            if (forms != null) {
                var number = parseFloat(String(capture).replace(/[^\d.\-]/g, ''));
                return isNaN(number) ? forms.split('|')[0] : _pluralForm(number, forms.split('|'));
            }
            if (whole.indexOf(':t') !== -1) {
                var core = _norm(capture);
                var inner = _lookup(core);
                if (inner == null && /^[a-z]/.test(core)) {
                    // Upstream lower-cases a label for the middle of a sentence.
                    inner = _lookup(core.charAt(0).toUpperCase() + core.slice(1));
                    if (inner != null) inner = inner.charAt(0).toLowerCase() + inner.slice(1);
                }
                return inner == null ? capture : inner;
            }
            return capture;
        });
    }

    function _lookup(core) {
        if (!_exact || !core) return null;
        var hit = _exact.get(core);
        if (hit != null) return hit;
        if (_cache.has(core)) return _cache.get(core);
        var out = null;
        for (var i = 0; i < _templates.length; i++) {
            var t = _templates[i];
            var m = t.re.exec(core);
            if (!m) continue;
            var captures = [];
            for (var j = 0; j < t.order.length; j++) captures[t.order[j]] = m[j + 1];
            out = _fill(t.value, captures);
            break;
        }
        if (_cache.size > 5000) _cache.clear();
        _cache.set(core, out);
        return out;
    }

    function _worthNoting(core) {
        return /[A-Za-z]{2,}/.test(core) && !/^[0-9a-f]{8,}$/i.test(core) && core.length < 400;
    }

    function _note(core, where) {
        if (!_worthNoting(core) || _quiet.has(core)) return;
        var seen = _missing.get(core);
        if (seen) { seen.count++; return; }
        if (_missing.size >= MISSING_CAP) return;
        _missing.set(core, { count: 1, where: where || '' });
    }

    // English text in, the chosen language out; null when unknown.
    function translate(text) {
        if (_lang === 'en' || text == null) return null;
        var raw = String(text);
        var core = _norm(raw);
        if (!core || !/[A-Za-z]/.test(core)) return null;
        var out = _lookup(core);
        // A loose template ("{0}: {1}") that changed nothing is no translation.
        if (out == null || out === core) return null;
        var lead = /^\s*/.exec(raw)[0];
        var tail = /\s*$/.exec(raw)[0];
        return (lead ? ' ' : '') + out + (tail && raw.trim() ? ' ' : '');
    }

    // For fork code that builds text itself: the translation or the English.
    function t(text) {
        var out = translate(text);
        return out == null ? String(text) : out.trim();
    }

    // ---- the page --------------------------------------------------------

    function _skipped(node) {
        var el = node.nodeType === 1 ? node : node.parentElement;
        if (!el || !el.closest) return true;
        if (SKIP_TAGS[el.tagName] && !(FIELDS[el.tagName] && node === el)) return true;
        var skip = el.closest(SKIP);
        if (!skip) return false;
        var allow = el.closest(ALLOW);
        return !(allow && skip.contains(allow));
    }

    function _textNode(node) {
        if (_ours.has(node)) return;
        var value = node.nodeValue;
        var seen = _texts.get(node);
        if (seen && seen.out === value) return;
        if (_lang === 'en') {
            if (seen) _texts.delete(node);
            return;
        }
        var out = translate(value);
        if (out == null) {
            if (seen) _texts.delete(node);
            if (value && value.trim()) _note(_norm(value), node.parentElement && node.parentElement.tagName);
            return;
        }
        _texts.set(node, { orig: value, out: out });
        node.nodeValue = out;
    }

    function _attributes(el) {
        if (!el.getAttribute) return;
        var seen = _attrs.get(el);
        for (var i = 0; i < ATTRS.length; i++) {
            var name = ATTRS[i];
            var value = el.getAttribute(name);
            if (value == null) continue;
            var prev = seen && seen[name];
            if (prev && prev.out === value) continue;
            if (_lang === 'en') continue;
            var out = translate(value);
            if (out == null) {
                if (prev) delete seen[name];
                if (value.trim()) _note(_norm(value), '@' + name);
                continue;
            }
            if (!seen) { seen = {}; _attrs.set(el, seen); }
            seen[name] = { orig: value, out: out.trim() };
            el.setAttribute(name, out.trim());
        }
    }

    // "Tap <0> to join.": an element with its own words around inline
    // children. Icons and other non-inline children may only lead or trail.
    function _mixedKey(el) {
        var nodes = el.childNodes;
        if (!nodes.length || nodes.length > 24) return null;
        var parts = [];
        var slots = [];
        var words = false;
        var started = false;
        var trailing = false;
        for (var i = 0; i < nodes.length; i++) {
            var node = nodes[i];
            if (node.nodeType === 3) {
                if (node.nodeValue.trim()) {
                    if (trailing) return null;
                    words = true;
                    started = true;
                }
                parts.push(node.nodeValue);
            } else if (node.nodeType === 1 && PHRASE[node.tagName]) {
                if (trailing) return null;
                started = true;
                parts.push('<' + slots.length + '>');
                slots.push(node);
            } else if (node.nodeType === 1) {
                if (started) trailing = true;
            }
        }
        if (!words || !slots.length) return null;
        return { key: _norm(parts.join('')), slots: slots };
    }

    function _rebuild(el, found, value) {
        var original = Array.prototype.slice.call(el.childNodes);
        var lead = [];
        var tail = [];
        var i = 0;
        while (i < original.length && original[i].nodeType === 1 && !PHRASE[original[i].tagName]) lead.push(original[i++]);
        var j = original.length - 1;
        while (j >= i && original[j].nodeType === 1 && !PHRASE[original[j].tagName]) tail.unshift(original[j--]);
        var used = {};
        var out = lead.slice();
        value.split(/(<\d>)/).forEach(function(part) {
            var m = /^<(\d)>$/.exec(part);
            if (m) {
                var slot = found.slots[+m[1]];
                if (slot && !used[m[1]]) { out.push(slot); used[m[1]] = true; }
                return;
            }
            if (!part) return;
            var text = document.createTextNode(part);
            _ours.add(text);
            out.push(text);
        });
        found.slots.forEach(function(slot, index) { if (!used[index]) out.push(slot); });
        out = out.concat(tail);
        while (el.firstChild) el.removeChild(el.firstChild);
        out.forEach(function(node) { el.appendChild(node); });
        _mixed.set(el, { nodes: original, out: out });
    }

    function _mixedElement(el) {
        var seen = _mixed.get(el);
        if (seen) {
            var same = seen.out.length === el.childNodes.length && seen.out.every(function(node, i) {
                return el.childNodes[i] === node;
            });
            if (same) return true;
            _mixed.delete(el);
        }
        if (_lang === 'en') return false;
        var found = _mixedKey(el);
        if (!found) return false;
        var value = _lookup(found.key);
        // Not in the catalog: its own words are translated one by one (and
        // noted there when unknown).
        if (value == null) return false;
        _rebuild(el, found, value);
        return true;
    }

    function _walk(node, skipped) {
        if (node.nodeType === 3) {
            if (!skipped) _textNode(node);
            return;
        }
        if (node.nodeType !== 1 && node.nodeType !== 9 && node.nodeType !== 11) return;
        if (node.nodeType === 1) {
            if (FIELDS[node.tagName]) {
                if (!skipped) _attributes(node);
                return;
            }
            if (SKIP_TAGS[node.tagName]) return;
            if (node.matches(ALLOW)) skipped = false;
            else if (!skipped && node.matches(SKIP)) skipped = true;
            if (skipped && !node.querySelector(ALLOW)) return;
            if (!skipped) {
                _attributes(node);
                _mixedElement(node);
            }
        }
        var child = node.firstChild;
        while (child) {
            var next = child.nextSibling;
            _walk(child, skipped);
            child = next;
        }
    }

    function _visit(node) {
        if (!node || !node.isConnected) return;
        _walk(node, node.nodeType === 3 ? _skipped(node) : (node.nodeType === 1 && node.parentElement ? _skipped(node.parentElement) : false));
    }

    function _handle(records) {
        var roots = new Set();
        for (var i = 0; i < records.length; i++) {
            var r = records[i];
            if (r.type === 'childList') {
                for (var j = 0; j < r.addedNodes.length; j++) roots.add(r.addedNodes[j]);
                // An element we rebuilt that the app changed again.
                if (r.target.nodeType === 1 && _mixed.has(r.target)) roots.add(r.target);
            } else if (r.type === 'characterData') {
                // The app rewrote a node of ours: it is the app's text now.
                _ours.delete(r.target);
                roots.add(r.target);
            } else if (r.type === 'attributes') {
                if (!_skipped(r.target)) _attributes(r.target);
            }
        }
        roots.forEach(function(node) {
            // Skip nodes inside another root: their root walks them.
            var parent = node.parentNode;
            while (parent) {
                if (roots.has(parent)) return;
                parent = parent.parentNode;
            }
            _visit(node);
        });
    }

    function _run(fn) {
        if (_observer) _handle(_observer.takeRecords());
        fn();
        // Our own writes: never handled as the app's.
        if (_observer) _observer.takeRecords();
    }

    function _restoreAll(root) {
        var walker = document.createTreeWalker(root, 1 | 4);
        var nodes = [];
        var node = walker.currentNode;
        while (node) { nodes.push(node); node = walker.nextNode(); }
        nodes.forEach(function(n) {
            if (n.nodeType === 1) {
                var mixed = _mixed.get(n);
                if (mixed) {
                    while (n.firstChild) n.removeChild(n.firstChild);
                    mixed.nodes.forEach(function(child) { n.appendChild(child); });
                    _mixed.delete(n);
                }
                var attrs = _attrs.get(n);
                if (attrs) {
                    Object.keys(attrs).forEach(function(name) {
                        if (n.getAttribute(name) === attrs[name].out) n.setAttribute(name, attrs[name].orig);
                    });
                    _attrs.delete(n);
                }
            }
        });
        nodes.forEach(function(n) {
            if (n.nodeType !== 3) return;
            var seen = _texts.get(n);
            if (seen && n.nodeValue === seen.out) n.nodeValue = seen.orig;
            _texts.delete(n);
        });
    }

    function _start() {
        if (_observer || typeof MutationObserver === 'undefined') return;
        _observer = new MutationObserver(function(records) {
            _handle(records);
            _observer.takeRecords();
        });
        _observer.observe(document.documentElement, {
            subtree: true,
            childList: true,
            characterData: true,
            attributes: true,
            attributeFilter: ATTRS
        });
    }

    function _apply(lang) {
        var page = typeof document !== 'undefined' && document.documentElement;
        _run(function() {
            if (page) _restoreAll(page);
            _lang = lang;
            _catalog = lang === 'en' ? null : CATALOGS[lang];
            _plural = null;
            _missing = new Map();
            if (_catalog) _compile(_catalog, lang);
            else { _exact = null; _templates = []; _cache = new Map(); }
            if (!page) return;
            page.setAttribute('lang', lang);
            if (_catalog) _walk(page, false);
        });
        _tellNative(lang);
        _syncControl();
    }

    // ---- the native side -------------------------------------------------

    var _toldNative = null;

    function _tellNative(lang) {
        if (_toldNative === lang) return;
        _toldNative = lang;
        try {
            if (window.RatspeakAndroid && typeof window.RatspeakAndroid.setUiLanguage === 'function') {
                window.RatspeakAndroid.setUiLanguage(lang);
            }
        } catch (_) { /* an older shell: its words stay English */ }
        if (window.RS.invoke) {
            window.RS.invoke('set_ui_language', { args: { language: lang } }).catch(function() {});
        } else if (typeof document !== 'undefined' && document.readyState === 'loading') {
            document.addEventListener('DOMContentLoaded', function() {
                _toldNative = null;
                _tellNative(_lang);
            }, { once: true });
        }
    }

    // ---- Settings › Appearance › Language --------------------------------

    var TEXT = {
        label: 'Language',
        desc: 'Words of the app. Messages, names and channels stay as they were written.',
        system: 'System'
    };
    var _control = null;

    function _syncControl() {
        if (!_control) return;
        var pref = preference();
        Array.prototype.forEach.call(_control.querySelectorAll('button[data-value]'), function(button) {
            button.setAttribute('aria-checked', button.getAttribute('data-value') === pref ? 'true' : 'false');
        });
    }

    function setPreference(pref) {
        var value = pref === 'en' || pref === 'ru' ? pref : 'system';
        var store = _storage();
        if (store) {
            if (value === 'system') store.removeItem(STORE_KEY);
            else store.setItem(STORE_KEY, value);
        }
        var lang = _resolve(value);
        if (lang !== _lang) _apply(lang);
        else _syncControl();
        return lang;
    }

    function mount() {
        var panel = document.getElementById('panel-settings-appearance');
        if (!panel || document.getElementById('settings-language')) return false;
        var group = document.createElement('div');
        group.className = 'ui-group';
        group.innerHTML =
            '<div class="ui-prop settings-prop-stack" id="settings-language">' +
                '<span class="ui-prop-text"><span class="ui-prop-label" id="settings-language-label"></span>' +
                '<span class="ui-prop-desc" id="settings-language-desc"></span></span>' +
                '<div class="ui-seg ui-seg--block" role="radiogroup" id="settings-language-choice" ' +
                    'aria-labelledby="settings-language-label" aria-describedby="settings-language-desc">' +
                    '<button type="button" role="radio" aria-checked="false" data-value="system"></button>' +
                    '<button type="button" role="radio" aria-checked="false" data-value="en" lang="en" translate="no">English</button>' +
                    '<button type="button" role="radio" aria-checked="false" data-value="ru" lang="ru" translate="no">Русский</button>' +
                '</div>' +
            '</div>';
        group.querySelector('#settings-language-label').textContent = TEXT.label;
        group.querySelector('#settings-language-desc').textContent = TEXT.desc;
        group.querySelector('button[data-value="system"]').textContent = TEXT.system;
        panel.insertBefore(group, panel.firstChild);
        _control = group.querySelector('#settings-language-choice');
        _control.addEventListener('click', function(e) {
            var button = e.target.closest('button[data-value]');
            if (button) setPreference(button.getAttribute('data-value'));
        });
        _syncControl();
        return true;
    }

    // What was shown in English with no translation, most seen first; for
    // filling the catalog (see fork/i18n/README.md).
    function missing() {
        var list = [];
        _missing.forEach(function(info, text) { list.push({ text: text, count: info.count, where: info.where }); });
        list.sort(function(a, b) { return b.count - a.count; });
        return list;
    }

    window.RS.i18n = {
        text: TEXT,
        language: function() { return _lang; },
        preference: preference,
        setPreference: setPreference,
        systemLanguage: systemLanguage,
        translate: translate,
        t: t,
        missing: missing,
        mount: mount,
        _compile: _compile,
        _lookup: _lookup
    };

    if (typeof document !== 'undefined' && document.documentElement) {
        _start();
        var first = _resolve(preference());
        if (first !== 'en') _apply(first);
        else _tellNative('en');
        if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount);
        else mount();
        if (window.addEventListener) {
            window.addEventListener('languagechange', function() {
                if (preference() === 'system') setPreference('system');
            });
        }
    }
})();
