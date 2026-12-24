/**
 * Auth chrome. One control at a time, never both:
 * - Signed out: the page's own Login / Account item.
 * - Signed in: one profile control (photo → initials → placeholder icon) whose
 *   click opens Account / Sign out.
 *
 * HTML pages (.topnav / .topbar): the Login / Account links are hidden while
 * signed in and the avatar button sits in their place, in the document flow.
 *
 * Makepad homes (canvas, no HTML nav): nothing is drawn over the canvas. The
 * wasm chip itself reads Login / Account or the initials (`#auth=XX`, written
 * by firebase-init.js); a click on the initials sets `#authmenu`, and this
 * script opens a temporary Account / Sign out menu at that click. The menu
 * closes on the next press outside it, Escape, scroll or resize.
 */
(function () {
  "use strict";

  var ACCOUNT =
    (typeof window !== "undefined" && window.__SITE_ACCOUNT_HREF__) || "/account";
  if (ACCOUNT === "#") ACCOUNT = "/account";

  var MENU_ONLY_ID = "site-auth-session-menu";
  var bound = false;
  var docCloserBound = false;
  // Last press anywhere (capture phase): where the Makepad chip was clicked.
  var lastPress = null;
  // When a press outside the menu closed it. The same press on the chip then
  // asks for the menu again (`#authmenu`); that ask is a "close", not a reopen.
  var menuClosedAt = 0;

  function tr(key, english) {
    try {
      if (typeof window.siteT === "function") return window.siteT(key, english);
    } catch (_) {}
    return english;
  }

  function el(tag, attrs, kids) {
    var n = document.createElement(tag);
    if (attrs) {
      Object.keys(attrs).forEach(function (k) {
        if (k === "className") n.className = attrs[k];
        else if (k === "text") n.textContent = attrs[k];
        else if (k === "hidden") n.hidden = !!attrs[k];
        else if (k.indexOf("on") === 0 && typeof attrs[k] === "function") {
          n.addEventListener(k.slice(2).toLowerCase(), attrs[k]);
        } else if (attrs[k] != null && attrs[k] !== false) {
          n.setAttribute(k, attrs[k] === true ? "" : String(attrs[k]));
        }
      });
    }
    (kids || []).forEach(function (c) {
      if (c) n.appendChild(c);
    });
    return n;
  }

  function htmlNav() {
    // Prefer .topnav: legal pages wrap it in <header class="topbar">, and the
    // language slot (#site-lang-chrome) is a child of .topnav, not .topbar.
    return document.querySelector(".topnav") || document.querySelector(".topbar");
  }

  /** Every topnav entry that means "go sign in / open account" while signed out. */
  function authEntryLinks() {
    var n = htmlNav();
    if (!n) return [];
    var marked = n.querySelectorAll(
      'a[data-nav="login"], a[data-nav="account"], a.site-auth-login'
    );
    if (marked.length) return Array.prototype.slice.call(marked);
    return Array.prototype.slice.call(n.querySelectorAll('a[href="/account"]'));
  }

  function setAuthEntriesVisible(show) {
    authEntryLinks().forEach(function (a) {
      a.hidden = !show;
    });
  }

  function initialsFromName(name) {
    var parts = String(name || "").trim().split(/\s+/).filter(Boolean);
    if (parts.length >= 2) return (parts[0].charAt(0) + parts[1].charAt(0)).toUpperCase();
    if (parts.length === 1 && parts[0].length >= 1) return parts[0].slice(0, 2).toUpperCase();
    return "";
  }

  /** photo → initials → placeholder. `noPhoto` skips a photo that failed to load. */
  function identity(user, noPhoto) {
    if (!user) return null;
    if (user.photoURL && !noPhoto) {
      return {
        kind: "photo",
        url: user.photoURL,
        label: user.displayName || user.email || tr("account", "Account"),
      };
    }
    var fromName = initialsFromName(user.displayName);
    if (fromName) return { kind: "text", text: fromName, label: user.displayName };
    var email = (user.email || "").trim();
    if (email.length >= 1) return { kind: "text", text: email.slice(0, 2).toUpperCase(), label: email };
    var phone = (user.phoneNumber || "").replace(/\D/g, "");
    if (phone.length >= 2) return { kind: "text", text: phone.slice(-2), label: user.phoneNumber };
    return { kind: "anon", label: tr("account", "Account") };
  }

  function personIcon() {
    var ns = "http://www.w3.org/2000/svg";
    var svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("width", "16");
    svg.setAttribute("height", "16");
    svg.setAttribute("aria-hidden", "true");
    var path = document.createElementNS(ns, "path");
    path.setAttribute("fill", "currentColor");
    path.setAttribute(
      "d",
      "M12 12a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9zm0 2c-4.4 0-8 2.2-8 5v2h16v-2c0-2.8-3.6-5-8-5z"
    );
    svg.appendChild(path);
    return svg;
  }

  function ensureHtmlHost() {
    var n = htmlNav();
    if (!n) return null;
    var host = n.querySelector("#site-auth-chrome");
    if (!host) {
      host = el("span", { id: "site-auth-chrome", className: "site-auth-chrome" });
      var lang = n.querySelector("#site-lang-chrome");
      if (lang && lang.parentNode) lang.parentNode.insertBefore(host, lang);
      else n.appendChild(host);
    }
    return host;
  }

  function setMenuOpen(host, open) {
    if (!host) return;
    var menu = host.querySelector(".site-auth-menu");
    var who = host.querySelector(".site-auth-avatar");
    if (menu) menu.hidden = !open;
    if (who) who.setAttribute("aria-expanded", open ? "true" : "false");
  }

  /** Fill the avatar button with exactly one face: photo, initials or icon. */
  function fillAvatar(who, user, noPhoto) {
    var id = identity(user, noPhoto);
    who.textContent = "";
    who.title = id.label;
    who.setAttribute("aria-label", id.label);
    if (id.kind === "photo") {
      who.className = "site-auth-avatar site-auth-avatar--photo";
      who.appendChild(
        el("img", {
          src: id.url,
          alt: "",
          width: "28",
          height: "28",
          referrerpolicy: "no-referrer",
          onError: function () {
            // Photo blocked or gone: initials (or the icon) instead.
            fillAvatar(who, user, true);
          },
        })
      );
    } else if (id.kind === "anon") {
      who.className = "site-auth-avatar site-auth-avatar--text site-auth-avatar--anon";
      who.appendChild(personIcon());
    } else {
      who.className = "site-auth-avatar site-auth-avatar--text";
      who.textContent = id.text;
    }
  }

  function menuItems(onSignOut) {
    return [
      el("a", {
        className: "site-auth-menu-item",
        href: ACCOUNT,
        role: "menuitem",
        text: tr("account", "Account"),
      }),
      el("button", {
        type: "button",
        className: "site-auth-menu-item site-auth-logout",
        role: "menuitem",
        text: tr("acct_sign_out", "Sign out"),
        onClick: onSignOut,
      }),
    ];
  }

  function buildAvatarMenu(user, auth, host) {
    host.textContent = "";
    host.className = "site-auth-chrome site-auth-chrome--menu";

    var who = el("button", {
      type: "button",
      "aria-haspopup": "menu",
      "aria-expanded": "false",
    });
    fillAvatar(who, user, false);

    var menu = el(
      "div",
      { className: "site-auth-menu", role: "menu", hidden: true },
      menuItems(function () {
        setMenuOpen(host, false);
        if (auth && typeof auth.signOut === "function") auth.signOut().catch(function () {});
      })
    );

    who.addEventListener("click", function (e) {
      e.preventDefault();
      e.stopPropagation();
      setMenuOpen(host, menu.hidden);
    });

    host.appendChild(who);
    host.appendChild(menu);
  }

  // ---- Makepad home: a temporary menu at the chip's click ----

  function closeMenuOnly() {
    var host = document.getElementById(MENU_ONLY_ID);
    if (host && host.parentNode) host.parentNode.removeChild(host);
    document.removeEventListener("pointerdown", onMenuOnlyPress, true);
    document.removeEventListener("keydown", onMenuOnlyKey, true);
    window.removeEventListener("wheel", onMenuOnlyDismiss, true);
    window.removeEventListener("resize", onMenuOnlyDismiss);
  }

  function onMenuOnlyPress(e) {
    var host = document.getElementById(MENU_ONLY_ID);
    if (!host || host.contains(e.target)) return;
    menuClosedAt = Date.now();
    closeMenuOnly();
  }

  function onMenuOnlyKey(e) {
    if (e.key === "Escape") closeMenuOnly();
  }

  function onMenuOnlyDismiss() {
    closeMenuOnly();
  }

  /** Under the click (above it near the bottom, e.g. a footer link), inside the window. */
  function placeAtPress(host) {
    var p = lastPress;
    if (!p || Date.now() - p.t > 5000) return; // no click: CSS spot under the bar
    var r = host.getBoundingClientRect();
    var vw = window.innerWidth;
    var vh = window.innerHeight;
    var left = Math.min(Math.max(8, p.x - r.width / 2), Math.max(8, vw - r.width - 8));
    var top = p.y + 24;
    if (top + r.height > vh - 8) top = p.y - 24 - r.height;
    top = Math.max(8, top);
    host.style.left = Math.round(left) + "px";
    host.style.top = Math.round(top) + "px";
    host.style.right = "auto";
  }

  function showMakepadMenu(auth) {
    closeMenuOnly();
    var host = el(
      "div",
      { id: MENU_ONLY_ID, className: "site-auth-menu site-auth-menu--makepad", role: "menu" },
      menuItems(function () {
        closeMenuOnly();
        if (typeof auth.signOut === "function") auth.signOut().catch(function () {});
      })
    );
    document.body.appendChild(host);
    placeAtPress(host);
    setTimeout(function () {
      if (!document.getElementById(MENU_ONLY_ID)) return;
      document.addEventListener("pointerdown", onMenuOnlyPress, true);
      document.addEventListener("keydown", onMenuOnlyKey, true);
      window.addEventListener("wheel", onMenuOnlyDismiss, true);
      window.addEventListener("resize", onMenuOnlyDismiss);
    }, 0);
  }

  function openMakepadAuthMenu(auth) {
    if (Date.now() - menuClosedAt < 700) return; // the chip was pressed to close it
    if (document.getElementById(MENU_ONLY_ID)) {
      closeMenuOnly();
      return;
    }
    if (!auth) return;
    if (auth.currentUser) {
      showMakepadMenu(auth);
      return;
    }
    // Initials from an earlier session (`#auth=` / the chip cache) while
    // Firebase is still restoring — or the session is gone. Wait for Firebase:
    // still signed in → the menu; signed out → the account page, as Login does.
    var ready =
      typeof auth.authStateReady === "function" ? auth.authStateReady() : Promise.resolve();
    ready
      .then(function () {
        if (auth.currentUser) showMakepadMenu(auth);
        else location.assign(ACCOUNT);
      })
      .catch(function () {
        location.assign(ACCOUNT);
      });
  }

  function paint(user, auth) {
    try {
      var nav = htmlNav();
      if (nav) {
        var host = ensureHtmlHost();
        if (!host) return;
        if (!user) {
          host.textContent = "";
          host.className = "site-auth-chrome";
          setAuthEntriesVisible(true);
          return;
        }
        setAuthEntriesVisible(false);
        buildAvatarMenu(user, auth, host);
        return;
      }
      // Makepad home: the wasm chip shows Login / initials; only the open
      // menu belongs to this script, and a session change closes it.
      closeMenuOnly();
    } catch (_) {}
  }

  /** Drop `authmenu` from the hash; keep `l=` and `auth=`. */
  function clearAuthMenuHash() {
    var keep = (location.hash || "")
      .replace(/^#/, "")
      .split("&")
      .map(function (p) {
        return p.trim();
      })
      .filter(function (p) {
        return p && p.toLowerCase() !== "authmenu" && /^(auth|l)=/i.test(p);
      });
    var next = location.pathname + location.search + (keep.length ? "#" + keep.join("&") : "");
    try {
      history.replaceState(null, "", next);
    } catch (_) {}
  }

  function onAuthMenuHash() {
    var parts = (location.hash || "")
      .replace(/^#/, "")
      .split("&")
      .map(function (p) {
        return p.trim();
      })
      .filter(Boolean);
    if (parts.indexOf("authmenu") === -1) return;
    clearAuthMenuHash();
    try {
      if (window.__SITE_AUTH__) openMakepadAuthMenu(window.__SITE_AUTH__);
    } catch (_) {}
  }

  function bind(auth) {
    try {
      paint(auth.currentUser || null, auth);
      if (bound) return;
      bound = true;
      window.addEventListener("site:i18n", function () {
        try {
          paint(auth.currentUser || null, auth);
        } catch (_) {}
      });
      window.addEventListener("pageshow", function () {
        try {
          paint(auth.currentUser || null, auth);
        } catch (_) {}
      });
      window.addEventListener("hashchange", onAuthMenuHash);
      if (!docCloserBound) {
        docCloserBound = true;
        document.addEventListener(
          "click",
          function (e) {
            var host = document.getElementById("site-auth-chrome");
            if (!host || !host.classList.contains("site-auth-chrome--menu")) return;
            if (host.contains(e.target)) return;
            setMenuOpen(host, false);
          },
          true
        );
      }
      if (typeof auth.onAuthStateChanged === "function") {
        auth.onAuthStateChanged(
          function (user) {
            try {
              paint(user, auth);
            } catch (_) {}
          },
          function () {
            try {
              paint(null, auth);
            } catch (_) {}
          }
        );
      }
      window.__SITE_OPEN_AUTH_MENU__ = function () {
        try {
          openMakepadAuthMenu(auth);
        } catch (_) {}
      };
      onAuthMenuHash();
    } catch (_) {
      try {
        paint(null, auth);
      } catch (__) {}
    }
  }

  function start() {
    document.addEventListener(
      "pointerdown",
      function (e) {
        lastPress = { x: e.clientX, y: e.clientY, t: Date.now() };
      },
      true
    );
    var n = 0;
    var t = setInterval(function () {
      n += 1;
      if (window.__SITE_AUTH__) {
        clearInterval(t);
        try {
          bind(window.__SITE_AUTH__);
        } catch (_) {
          try {
            paint(null, null);
          } catch (__) {}
        }
        return;
      }
      if (n > 100) {
        clearInterval(t);
        // No auth on this page: leave the HTML Login visible.
        if (htmlNav()) {
          try {
            paint(null, null);
          } catch (_) {}
        }
      }
    }, 50);
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();
