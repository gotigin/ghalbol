// Firebase web app for ghalbol.com: Analytics on the HTML pages, nothing else. The site has no
// accounts and no sign-in. Bundled into static/js/firebase-init.js.
//
// Modes (never mixed — client/site-env.js, rule in sites/_shared/client/dev-mode.js):
//   Production (ghalbol.com) → Analytics.
//   Local / private LAN page → nothing is loaded or sent.
import { LOCAL_DEV } from "./site-env.js";
import { initializeApp } from "firebase/app";
import { getAnalytics } from "firebase/analytics";

const firebaseConfig = {
  apiKey: "AIzaSyBd34wBvzIxqunE_VBFTV91CR9Ijtmao7I",
  projectId: "ghalbol",
  messagingSenderId: "680984321038",
  appId: "1:680984321038:web:e8516762c34163c1d7705f",
  measurementId: "G-4JG0KBTYNY",
};

if (!LOCAL_DEV) {
  try {
    getAnalytics(initializeApp(firebaseConfig));
  } catch {
    // Offline, or blocked by the visitor: the page works the same without it.
  }
}
