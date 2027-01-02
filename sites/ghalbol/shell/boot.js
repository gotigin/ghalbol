// ghalbol.com start-up screen. Inlined into index.html by
// scripts/patch-web-shell.sh; runs before the Makepad module script.
//
// The ring shows real progress: the wasm download is counted as it streams
// (the decoded size is written into data-wasm-bytes at build time). After
// the download the page still has to compile and fetch its fonts and
// pictures, so the status changes to "Starting". The screen fades out when
// Makepad removes its own `.canvas_loader` element, which it does once the
// canvas has painted.
//
// Its words follow the visitor's language like the page does (#l=<code>, else
// the choice lang-nav.js stored): English first, then the pack's rows
// (boot_*, hero_title, hero_lede, about, privacy, support) from
// /i18n/<table>.tsv — the same file the wasm reads next, so the HTTP cache has it.
(function () {
  var boot = document.getElementById('boot');
  if (!boot) return;
  var arc = document.getElementById('boot-arc');
  var mark = document.getElementById('boot-mark');
  var status = document.getElementById('boot-status');
  var help = document.getElementById('boot-help');
  var tag = document.getElementById('boot-tag');
  var total = Number(boot.getAttribute('data-wasm-bytes')) || 0;
  var RING = 377;
  var DOWNLOAD_SHARE = 0.9; // the rest of the ring fills when the canvas paints
  var got = 0;
  var finished = false;
  var failed = false;
  var hopeless = false; // failed for good: a late "painted" sign is not believed
  var root = document.documentElement;
  var home = document.getElementById('home-text');
  // Under this screen, home.html takes no focus and is not read out.
  if (home) home.setAttribute('inert', '');

  // 0. Makepad's crash reporter POSTs to /api/crash and falls back to GET
  // /$report_error: a cargo-makepad dev server answers those, Firebase Hosting
  // has neither. Answer them here, without a request, so a failed start does
  // not also fill the console (and the Hosting logs) with 404s.
  function crashUrl(input) {
    try {
      var raw = typeof input === 'string' ? input : (input && input.url) || String(input || '');
      var url = new URL(raw, location.href);
      return url.origin === location.origin && /^\/(api\/crash|\$report_error)$/.test(url.pathname);
    } catch (e) {
      return false;
    }
  }
  if (window.fetch && window.Response) {
    var siteFetch = window.fetch;
    window.fetch = function (input) {
      if (crashUrl(input)) return Promise.resolve(new Response(null, { status: 204 }));
      return siteFetch.apply(this, arguments);
    };
  }
  if (navigator.sendBeacon) {
    var beacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = function (url, data) {
      return crashUrl(url) ? true : beacon(url, data);
    };
  }

  // 1. Words: English here, the visitor's pack when it arrives.
  var EN = {
    boot_loading: 'Loading…',
    boot_loading_pct: 'Loading {n}%',
    boot_starting: 'Starting…',
    boot_slow: 'A slow connection can take a little longer.',
    boot_failed: 'This page could not be loaded. Check the connection.',
    boot_failed_start: 'This page could not start. Try a hard refresh.',
    boot_no_webgl: 'This page needs WebGL, which this browser has switched off.',
    boot_reload: 'Reload'
  };
  var words = {};
  function word(key, n) {
    var text = words[key] || EN[key] || '';
    return n == null ? text : text.replace('{n}', String(n));
  }
  var RTL = ['ar', 'ur', 'fa', 'he', 'dv', 'ps', 'sd', 'ks', 'yi', 'ckb', 'ug'];
  function visitorLang() {
    var parts = String(location.hash || '').replace(/^#/, '').split('&');
    for (var i = 0; i < parts.length; i++) {
      var m = /^l=(.+)$/i.exec(parts[i].trim());
      if (!m) continue;
      // A broken escape (`#l=%E0`) must not stop this script, or the screen
      // never leaves: skip it, as lang-nav.js does.
      try {
        return decodeURIComponent(m[1]);
      } catch (e) {}
    }
    try {
      return localStorage.getItem('gotigin.site.lang') || 'en';
    } catch (e) {
      return 'en';
    }
  }
  function tableOf(code) {
    switch (code) {
      case 'pt-BR': return 'pt';
      case 'es-MX': return 'es';
      case 'yue': return 'zh-Hant';
      case 'gom': return 'kok';
      default: return code;
    }
  }

  function setProgress(p) {
    if (p < 0) p = 0;
    if (p > 1) p = 1;
    arc.style.strokeDashoffset = String(RING * (1 - p));
    mark.setAttribute('aria-valuenow', String(Math.round(p * 100)));
  }
  var sayingKey = 'boot_loading';
  var sayingN = null;
  var slow = false;
  function say(key, n) {
    sayingKey = key;
    sayingN = n;
    var text = word(key, n);
    var shown = slow ? text + ' ' + word('boot_slow') : text;
    if (status.textContent !== shown) status.textContent = shown;
  }

  // 2. Count the wasm bytes as they arrive.
  var nativeFetch = window.fetch;
  if (nativeFetch && window.ReadableStream && window.Response && total > 0) {
    window.fetch = function (input) {
      var url = typeof input === 'string' ? input : (input && input.url) || '';
      // Nothing can run it: spare the visitor the download.
      if (hopeless && /\.wasm(\?|$)/.test(url)) return Promise.reject(new TypeError('ghalbol.com: this browser cannot start the canvas'));
      var pending = nativeFetch.apply(this, arguments);
      if (!/\.wasm(\?|$)/.test(url)) return pending;
      pending.catch(function () {
        fail('boot_failed');
      });
      return pending.then(function (res) {
        try {
          if (!res.ok) {
            console.warn('ghalbol.com: wasm download answered ' + res.status);
            fail('boot_failed');
            return res;
          }
          if (!res.body) return res;
          var reader = res.body.getReader();
          var counted = new ReadableStream({
            pull: function (controller) {
              return reader.read().then(function (step) {
                if (step.done) {
                  controller.close();
                  window.fetch = nativeFetch;
                  downloaded = true;
                  movedAt = Date.now();
                  if (!finished && !failed) {
                    setProgress(DOWNLOAD_SHARE);
                    say('boot_starting');
                  }
                  return;
                }
                got += step.value.byteLength;
                movedAt = Date.now();
                if (!finished && !failed) {
                  var part = Math.min(1, got / total);
                  setProgress(part * DOWNLOAD_SHARE);
                  say('boot_loading_pct', Math.round(part * 100));
                }
                controller.enqueue(step.value);
              });
            },
            cancel: function (reason) {
              return reader.cancel(reason);
            }
          });
          return new Response(counted, { status: res.status, statusText: res.statusText, headers: res.headers });
        } catch (e) {
          return res;
        }
      });
    };
  }

  // A start that stands still for half a minute without naming an error gets
  // the text too. If the canvas paints after all, finish() goes back to it.
  var downloaded = false;
  var movedAt = Date.now();
  var stallTimer = window.setInterval(function () {
    if (finished || failed) return window.clearInterval(stallTimer);
    if (document.hidden) movedAt = Date.now(); // a tab in the background is slowed down
    else if (Date.now() - movedAt > 30000) fail(downloaded ? 'boot_failed_start' : 'boot_failed');
  }, 1000);

  // 3. A second line that changes, so a long wait is not a still picture.
  var lines = (tag.getAttribute('data-lines') || '').split('|').filter(Boolean);
  var still = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  var lineAt = 0;
  var lineTimer = 0;
  if (lines.length > 1 && !still) {
    lineTimer = window.setInterval(function () {
      tag.classList.add('boot-tag--out');
      window.setTimeout(function () {
        lineAt = (lineAt + 1) % lines.length;
        tag.textContent = lines[lineAt];
        tag.classList.remove('boot-tag--out');
      }, 320);
    }, 2800);
  }

  // The visitor's pack: translate what is on screen and what comes next.
  var code = visitorLang();
  var table = tableOf(code);
  if (code !== 'en' && /^[A-Za-z-]+$/.test(table) && siteFetch) {
    boot.setAttribute('lang', code);
    boot.setAttribute('dir', RTL.indexOf(code.split('-')[0].toLowerCase()) !== -1 ? 'rtl' : 'ltr');
    siteFetch('./i18n/' + table + '.tsv', { cache: 'default' })
      .then(function (r) { return r.ok ? r.text() : ''; })
      .then(function (text) {
        if (!text || /^\s*</.test(text)) return; // an HTML fallback page is not a pack
        var pack = {};
        text.split('\n').forEach(function (line) {
          var tab = line.indexOf('\t');
          if (tab < 1) return;
          var value = line.slice(tab + 1).replace(/\r$/, '');
          if (value && value.indexOf('@@EN@@') !== 0) pack[line.slice(0, tab).trim()] = value;
        });
        Object.keys(EN).forEach(function (key) {
          if (pack[key]) words[key] = pack[key];
        });
        if (pack.hero_title && pack.hero_lede) {
          // The last line is the company's legal name: it stays as it is.
          lines = [pack.hero_title, pack.hero_lede, lines[lines.length - 1]];
          lineAt = 0;
          tag.textContent = lines[0];
        }
        var marked = boot.querySelectorAll('[data-boot]');
        for (var i = 0; i < marked.length; i++) {
          var key = marked[i].getAttribute('data-boot');
          var value = words[key] || pack[key];
          if (value) marked[i].textContent = value;
        }
        if (words.boot_loading) mark.setAttribute('aria-label', 'GhalBol — ' + words.boot_loading);
        say(sayingKey, sayingN);
      })
      .catch(function () {}); // English stays
  }

  // 4. Say so when it is slow, and say so when it failed. A start that is
  // still not on screen after 15 s also gets the Reload and help links, so no
  // failure this screen cannot name leaves the visitor without a way on.
  var slowTimer = window.setTimeout(function () {
    if (finished || failed) return;
    slow = true;
    say(sayingKey, sayingN);
    help.hidden = false;
  }, 15000);
  var consoleError = console.error;
  function fail(key, forGood) {
    if (finished) return;
    if (forGood) hopeless = true;
    if (failed) return;
    failed = true;
    window.clearInterval(lineTimer);
    window.clearTimeout(slowTimer);
    boot.classList.add('boot--failed');
    boot.setAttribute('aria-busy', 'false');
    slow = false;
    say(key);
    help.hidden = false;
    showHome();
  }
  // The page as text (home.html), with this screen's message as its last line.
  function showHome() {
    if (!home) return;
    home.removeAttribute('inert');
    var pictures = home.querySelectorAll('img[data-src]');
    for (var i = 0; i < pictures.length; i++) {
      pictures[i].src = pictures[i].getAttribute('data-src');
      pictures[i].removeAttribute('data-src');
    }
    // The links beside Reload are all on the page itself.
    help.textContent = '';
    help.appendChild(reload);
    document.getElementById('home-text-foot').appendChild(boot);
    root.classList.remove('site-starting');
    // Its words in the visitor's language, as on the other HTML pages.
    status.setAttribute('data-i18n', sayingKey);
    status.setAttribute('data-i18n-en', EN[sayingKey]);
    reload.setAttribute('data-i18n', 'boot_reload');
    reload.setAttribute('data-i18n-en', EN.boot_reload);
    var i18n = document.createElement('script');
    i18n.src = './js/site-i18n.js';
    document.body.appendChild(i18n);
    var langButton = document.getElementById('home-text-lang');
    langButton.hidden = false;
    langButton.textContent = code.toUpperCase();
    langButton.addEventListener('click', function () {
      if (window.__SITE_OPEN_LANG__) window.__SITE_OPEN_LANG__();
    });
    window.addEventListener('gotigin:lang', function (event) {
      langButton.textContent = event.detail.lang.toUpperCase();
    });
    // The buttons of the text page point at its own sections; #product is the old name of the last one.
    var section = { '#story': 'story', '#see': 'see', '#get': 'get', '#product': 'get' }[location.hash];
    if (section) document.getElementById(section).scrollIntoView();
  }
  var reload = document.getElementById('boot-reload');
  if (reload) reload.addEventListener('click', function () { location.reload(); });
  // What a wasm start that cannot go on looks like: a trap, a refused or
  // broken compile (CSP without 'wasm-unsafe-eval' gives CompileError), the
  // bridge's "Wasm object is undefined", or an eval refused by the policy.
  var WASM_FAIL = /time not implemented|unreachable|RuntimeError|CompileError|LinkError|WebAssembly\.|Wasm object is undefined|EvalError/i;
  // After a trap the canvas stays dead, although Makepad's timer still takes
  // its loader away as if it had painted.
  var TRAP = /RuntimeError|unreachable/i;
  // The page's own modules did not arrive (each browser words it differently).
  var MODULE_FAIL = /dynamically imported module|importing a module script failed/i;
  function ownScript(from) {
    try {
      var url = new URL(from, location.href);
      if (url.origin !== location.origin) return false;
      return url.pathname === location.pathname || /^\/makepad_(platform|wasm_bridge)\//.test(url.pathname);
    } catch (e) {
      return false;
    }
  }
  window.addEventListener('error', function (event) {
    var from = (event && event.filename) || '';
    var msg = String((event && event.message) || '');
    // Only a failure of the page's own start-up counts: errors from other
    // scripts (analytics, a blocked request) do not stop the canvas.
    if (WASM_FAIL.test(msg) || (from && ownScript(from))) fail('boot_failed_start', TRAP.test(msg));
  });
  window.addEventListener('unhandledrejection', function (event) {
    var reason = event && event.reason;
    var msg = reason && (reason.message || String(reason)) || '';
    if (WASM_FAIL.test(msg)) fail('boot_failed_start', TRAP.test(msg));
    else if (MODULE_FAIL.test(msg)) fail('boot_failed');
  });
  // The bridge reports a failed compile with console.error and carries on.
  console.error = function () {
    try {
      var text = Array.prototype.map.call(arguments, function (a) {
        return a && a.message ? a.name + ': ' + a.message : String(a);
      }).join(' ');
      if (WASM_FAIL.test(text)) fail('boot_failed_start', TRAP.test(text));
    } catch (e) {}
    return consoleError.apply(console, arguments);
  };
  document.addEventListener('securitypolicyviolation', function (event) {
    var blocked = String((event && event.blockedURI) || '');
    if (blocked === 'wasm-eval' || blocked === 'eval') fail('boot_failed_start');
  });
  try {
    // Makepad draws with WebGL 2 only.
    if (!document.createElement('canvas').getContext('webgl2')) fail('boot_no_webgl', true);
  } catch (e) {}
  if (typeof WebAssembly !== 'object' || !('noModule' in document.createElement('script'))) {
    fail('boot_failed_start', true);
  }

  // 5. Leave when the canvas has painted.
  function finish() {
    if (finished || hopeless) return;
    finished = true;
    window.clearInterval(lineTimer);
    window.clearTimeout(slowTimer);
    window.fetch = nativeFetch;
    console.error = consoleError;
    if (failed) {
      boot.classList.remove('boot--failed');
      root.classList.add('site-starting');
      window.scrollTo(0, 0);
    }
    help.hidden = true;
    setProgress(1);
    boot.setAttribute('aria-busy', 'false');
    boot.classList.add('boot--done');
    window.setTimeout(function () {
      if (boot.parentNode) boot.parentNode.removeChild(boot);
      if (home) home.hidden = true; // the canvas shows the same words now
    }, 400);
  }
  function loaderGone() {
    return document.getElementsByClassName('canvas_loader').length === 0;
  }
  if (window.MutationObserver) {
    var watch = new MutationObserver(function () {
      if (loaderGone()) {
        watch.disconnect();
        finish();
      }
    });
    watch.observe(document.body, { childList: true });
  } else {
    var poll = window.setInterval(function () {
      if (loaderGone()) {
        window.clearInterval(poll);
        finish();
      }
    }, 100);
  }
})();
