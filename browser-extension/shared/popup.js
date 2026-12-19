// NOVA Download Capture — popup. Shows the connection status between this
// extension and the NOVA desktop app and lets the user trigger a reconnect.
"use strict";

(function () {
  const g = globalThis;
  const isPromiseApi =
    typeof g.browser !== "undefined" &&
    g.browser &&
    g.browser.runtime &&
    typeof g.browser.runtime.getBrowserInfo === "function";
  const api = isPromiseApi ? g.browser : g.chrome;

  const lang = String((g.navigator && g.navigator.language) || "ar").toLowerCase();
  const locale = lang.startsWith("ar") ? "ar" : lang.startsWith("fr") ? "fr" : "en";

  const STR = {
    ar: {
      subtitle: "إضافة التقاط روابط التحميل",
      checking: "جارٍ الفحص…",
      connected: "متصل بتطبيق NOVA",
      disconnected: "غير متصل بتطبيق NOVA",
      connectedDetail: (app) => `التطبيق جاهز (إصدار ${app || "—"}). اضغط أي زر تحميل في الصفحات وسيظهر في NOVA.`,
      disconnectedDetail: "تأكد من فتح تطبيق NOVA على جهازك، ثم اضغط «إعادة فحص الاتصال». إذا بقي غير متصل جرّب إعادة تحميل الإضافة من صفحة الإضافات أو إعادة تشغيل المتصفح (تظهر الإضافة كغير مفعّلة أو غير مثبتة).",
      reconnect: "إعادة فحص الاتصال",
      reconnecting: "جارٍ إعادة الاتصال…",
      howTitle: "كيف يعمل؟",
      how: [
        "افتح تطبيق NOVA على جهازك.",
        "اضغط على رابط أو زر تحميل في أي صفحة.",
        "تظهر نافذة الالتقاط في NOVA لتأكيد التحميل.",
        "إذا كان التطبيق مغلقًا، يكمل المتصفح التحميل بشكل طبيعي.",
      ],
      browsers: { chrome: "Chrome", brave: "Brave", edge: "Edge", firefox: "Firefox" },
    },
    en: {
      subtitle: "Download link capture extension",
      checking: "Checking…",
      connected: "Connected to NOVA",
      disconnected: "Not connected to NOVA",
      connectedDetail: (app) => `The app is ready (version ${app || "—"}). Click any download link or button on a page and it will open in NOVA.`,
      disconnectedDetail: "Make sure the NOVA desktop app is running, then click “Check connection again”. If it still shows not connected, reload the extension on the extensions page or restart the browser.",
      reconnect: "Check connection again",
      reconnecting: "Reconnecting…",
      howTitle: "How it works",
      how: [
        "Open the NOVA desktop app.",
        "Click a download link or download button on any page.",
        "NOVA shows a capture window to confirm the download.",
        "If the app is not running, the browser downloads normally.",
      ],
      browsers: { chrome: "Chrome", brave: "Brave", edge: "Edge", firefox: "Firefox" },
    },
    fr: {
      subtitle: "Extension de capture des liens de téléchargement",
      checking: "Vérification…",
      connected: "Connecté à NOVA",
      disconnected: "Non connecté à NOVA",
      connectedDetail: (app) => `L'application est prête (version ${app || "—"}). Cliquez sur un lien ou bouton de téléchargement dans une page pour l'ouvrir dans NOVA.`,
      disconnectedDetail: "Vérifiez que l'application NOVA est ouverte, puis cliquez sur « Vérifier la connexion ». Si l'état reste déconnecté, rechargez l'extension depuis la page des extensions ou redémarrez le navigateur.",
      reconnect: "Vérifier la connexion",
      reconnecting: "Reconnexion…",
      howTitle: "Comment ça marche",
      how: [
        "Ouvrez l'application NOVA.",
        "Cliquez sur un lien ou bouton de téléchargement dans une page.",
        "NOVA affiche une fenêtre de capture pour confirmer le téléchargement.",
        "Si l'application n'est pas ouverte, le navigateur télécharge normalement.",
      ],
      browsers: { chrome: "Chrome", brave: "Brave", edge: "Edge", firefox: "Firefox" },
    },
  };
  const s = STR[locale];

  const $ = (id) => document.getElementById(id);
  const dot = $("dot");
  const statusText = $("statusText");
  const detail = $("detail");
  const badge = $("browserBadge");
  const btn = $("reconnect");

  document.documentElement.lang = locale;
  document.documentElement.dir = locale === "ar" ? "rtl" : "ltr";
  $("subtitle").textContent = s.subtitle;
  $("howTitle").textContent = s.howTitle;
  const ol = $("howList");
  ol.innerHTML = "";
  for (const line of s.how) {
    const li = document.createElement("li");
    li.textContent = line;
    ol.appendChild(li);
  }
  btn.textContent = s.reconnect;

  function send(msg) {
    return new Promise((resolve) => {
      try {
        if (isPromiseApi) {
          api.runtime.sendMessage(msg).then(resolve).catch(() => resolve(null));
          return;
        }
        api.runtime.sendMessage(msg, (res) => {
          if (api.runtime.lastError) {
            resolve(null);
            return;
          }
          resolve(res ?? null);
        });
      } catch (_) {
        resolve(null);
      }
    });
  }

  function render(st, extra) {
    const connected = !!(st && st.connected);
    const browser = (st && st.browser) || "chrome";
    badge.textContent = (s.browsers && s.browsers[browser]) || browser;
    dot.className = "dot" + (connected ? " on" : extra && extra.pending ? " wait" : "");
    statusText.textContent = connected ? s.connected : extra && extra.pending ? s.reconnecting : s.disconnected;
    detail.textContent = connected ? s.connectedDetail(extra && extra.app) : s.disconnectedDetail;
    detail.className = "muted" + (!connected && !(extra && extra.pending) ? " hint" : "");
  }

  let current = { connected: false, browser: "chrome", app: null };

  async function refresh() {
    const st = await send({ type: "get-status" });
    if (st) current = st;
    render(current, { app: current.app });
  }

  btn.addEventListener("click", async () => {
    btn.disabled = true;
    btn.textContent = s.reconnecting;
    render({ connected: false, browser: current.browser }, { pending: true });
    const res = await send({ type: "reconnect" });
    if (res) current = { ...current, ...res };
    btn.disabled = false;
    btn.textContent = s.reconnect;
    render(current, { app: current.app });
    void refresh();
  });

  void refresh();
  const timer = setInterval(refresh, 2500);
  window.addEventListener("unload", () => clearInterval(timer));
})();
