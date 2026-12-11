// Interface própria do WhatsApp Lite dentro da página: largura ajustável da
// lista de conversas, desfoque de privacidade e editor de cores do tema.
//
// O host chama esta expressão com as preferências salvas. Mudanças voltam ao
// host por chrome.webview.postMessage e são revalidadas lá (settings.rs).
// Seletores usam só data-testid/aria e ids estáveis; se o WhatsApp mudar a
// página, o pior caso é um recurso parar de funcionar, nunca a página quebrar.
// Nada é criado com innerHTML (a página usa Trusted Types).
(function (initial) {
  "use strict";
  if (location.origin !== "https://web.whatsapp.com" || window.top !== window) return;

  // --------------------------------------------------------------- sons
  // O WhatsApp toca os toques com new Audio(URL estática): mensagem recebida,
  // enviada, fim de chamada e o toque de chamada (este com loop). O áudio da
  // chamada é WebRTC (srcObject) e as mensagens de voz são blob:, então nada
  // disso passa pelo filtro abaixo. Roda antes dos scripts do WhatsApp.
  const sound = { muteMessages: false, muteRingtone: false };
  const nativePlay = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function () {
    try {
      const src = this.currentSrc || this.src || "";
      if (!this.srcObject && src.startsWith("https://")) {
        if (this.loop ? sound.muteRingtone : sound.muteMessages) return Promise.resolve();
      }
    } catch (_) {}
    return nativePlay.apply(this, arguments);
  };

  // ---------------------------------------------------------------- estado
  const HEX = /^#[0-9a-f]{6}$/i;
  const SLOTS = [
    { id: "appBg", label: "Fundo geral e lista", vars: ["--WDS-surface-default", "--WDS-background-wash-plain", "--WDS-background-wash-inset", "--WDS-systems-chat-surface-tray", "--app-background", "--panel-background"] },
    { id: "chatBg", label: "Fundo da conversa", vars: ["--WDS-systems-chat-background-wallpaper"] },
    { id: "navBar", label: "Barra de ícones", vars: ["--WDS-components-surface-nav-bar", "--navbar-background"] },
    { id: "elevated", label: "Menus e painéis", vars: ["--WDS-surface-elevated-default", "--WDS-surface-emphasized", "--WDS-background-elevated-wash-plain", "--WDS-background-elevated-wash-inset", "--WDS-systems-bubble-surface-system", "--WDS-systems-bubble-surface-e2e"] },
    { id: "composer", label: "Caixa de texto", vars: ["--WDS-systems-chat-surface-composer", "--WDS-surface-elevated-emphasized"] },
    { id: "incoming", label: "Balão recebido", vars: ["--WDS-systems-bubble-surface-incoming", "--incoming-background"] },
    { id: "outgoing", label: "Balão enviado", vars: ["--WDS-systems-bubble-surface-outgoing", "--outgoing-background"] },
    { id: "text", label: "Texto principal", vars: ["--WDS-content-default", "--WDS-content-action-default", "--primary", "--primary-strong", "--message-primary"] },
    { id: "textMuted", label: "Texto secundário", vars: ["--WDS-content-deemphasized", "--WDS-systems-bubble-content-deemphasized", "--bubble-meta", "--icon"] },
    { id: "accent", label: "Cor de destaque", vars: ["--WDS-accent", "--WDS-content-action-emphasized", "--WDS-persistent-always-branded", "--WDS-content-external-link", "--input-border-active"] },
    { id: "readTicks", label: "Confirmação de leitura", vars: ["--WDS-content-read", "--icon-ack"] },
  ];
  const PRESETS = [
    { name: "Grafite", colors: { appBg: "#18181b", chatBg: "#111113", navBar: "#1f1f23", elevated: "#232328", composer: "#26262b", incoming: "#26262b", outgoing: "#3a3a44", text: "#ececf1", textMuted: "#9b9ba5", accent: "#a1a1aa", readTicks: "#7dd3fc" } },
    { name: "Meia-noite", colors: { appBg: "#0f172a", chatBg: "#0b1222", navBar: "#111a30", elevated: "#16213a", composer: "#1b2742", incoming: "#1b2742", outgoing: "#1e3a8a", text: "#e2e8f0", textMuted: "#8b9bb4", accent: "#60a5fa", readTicks: "#38bdf8" } },
    { name: "OLED", colors: { appBg: "#000000", chatBg: "#000000", navBar: "#0a0a0a", elevated: "#121212", composer: "#141414", incoming: "#161616", outgoing: "#1f2937", text: "#f5f5f5", textMuted: "#8a8a8a", accent: "#e5e5e5", readTicks: "#60a5fa" } },
    { name: "Lavanda", colors: { appBg: "#1a1625", chatBg: "#15121e", navBar: "#201b2d", elevated: "#251f34", composer: "#2a2339", incoming: "#2a2339", outgoing: "#4c3a78", text: "#efeaf8", textMuted: "#a59cb8", accent: "#b794f6", readTicks: "#7dd3fc" } },
  ];

  const bool = (v, d) => (typeof v === "boolean" ? v : d);
  const state = (() => {
    const s = initial && typeof initial === "object" ? initial : {};
    const blur = s.blur || {};
    const theme = s.theme || {};
    const colors = {};
    for (const slot of SLOTS) {
      const c = theme.colors && theme.colors[slot.id];
      if (typeof c === "string" && HEX.test(c)) colors[slot.id] = c.toLowerCase();
    }
    return {
      sidebarWidth: Math.round(Number(s.sidebarWidth)) || 0,
      sidebarWidthMax: Math.round(Number(s.sidebarWidthMax)) || 0,
      sound: { muteMessages: bool(s.sound && s.sound.muteMessages, false), muteRingtone: bool(s.sound && s.sound.muteRingtone, false) },
      theme: { enabled: bool(theme.enabled, false), colors },
      blur: {
        enabled: bool(blur.enabled, true),
        names: bool(blur.names, false),
        messages: bool(blur.messages, false),
        photos: bool(blur.photos, false),
        intensity: Math.min(24, Math.max(2, Number(blur.intensity) || 8)),
        revealOnHover: bool(blur.revealOnHover, true),
      },
    };
  })();

  Object.assign(sound, state.sound);
  state.sound = sound;
  const appVersion = typeof initial?.appVersion === "string" ? initial.appVersion : "";
  // Modo apresentação: só nesta sessão, nunca salvo.
  let presenting = false;

  const webview = window.chrome && window.chrome.webview;
  const post = webview && webview.postMessage.bind(webview);
  let saveTimer = 0;
  function save() {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      try {
        // Texto, não objeto: veja bridge.rs.
        if (post) post(JSON.stringify({ wl: "settings", data: state }));
      } catch (_) {}
    }, 250);
  }
  function send(wl) {
    try {
      if (post) post(JSON.stringify({ wl }));
    } catch (_) {}
  }

  // ------------------------------------------------------------------- CSS
  const NAME_SEL = '[data-testid="cell-frame-title"], [data-testid="conversation-info-header-chat-title-name"], [data-testid="chat-subtitle"]';
  const MSG_SEL = '[data-testid="cell-frame-secondary"], #main :is([data-pre-plain-text], .copyable-text):not(header *, footer *, .copyable-text *)';
  // Avatares com anel de status são <svg><image>. A barra de ícones fica de
  // fora (o ícone do Meta AI também é uma imagem).
  const PHOTO_SEL = ':is(#pane-side, #main, [data-testid="drawer-right"], [data-testid="drawer-left"]) :is(img:not(.emoji, [data-plain-text]), video, svg:has(image))';
  const BLUR_RULE = "filter: blur(var(--wl-blur, 8px)) !important; transition: filter .15s ease;";
  const REVEAL = (sel) => `html[data-wl-hover] :is(${sel}):hover { filter: none !important; }`;

  const STATIC_CSS = `
    /* drawer-left é a camada dos painéis que abrem sobre a lista (perfil, nova
       conversa...); precisa da mesma largura, senão sobra a divisória antiga. */
    html[data-wl-sidewidth] :is([data-wl-pane], [data-testid="drawer-left"]) { flex: 0 0 var(--wl-side-w) !important; width: var(--wl-side-w) !important;
      max-width: none !important; min-width: 0 !important; }
    .wl-resizer { position: fixed; z-index: 2147482000; width: 8px; margin-left: -4px; cursor: col-resize; touch-action: none; display: none; }
    .wl-resizer::after { content: ""; position: absolute; top: 0; bottom: 0; left: 3px; width: 2px; background: transparent; transition: background-color .12s ease; }
    .wl-resizer:hover::after, .wl-resizer.wl-dragging::after { background: var(--WDS-accent, #21c063); }
    html.wl-resizing, html.wl-resizing * { cursor: col-resize !important; user-select: none !important; }

    html[data-wl-blur~="names"] :is(${NAME_SEL}) { ${BLUR_RULE} }
    html[data-wl-blur~="messages"] :is(${MSG_SEL}) { ${BLUR_RULE} }
    html[data-wl-blur~="photos"] ${PHOTO_SEL} { ${BLUR_RULE} }
    ${REVEAL(NAME_SEL)}
    ${REVEAL(MSG_SEL)}
    ${REVEAL(PHOTO_SEL)}

    .wl-rail-item { display: flex; align-items: center; justify-content: center; width: 40px; height: 40px; flex: none; }
    .wl-rail-btn { all: unset; box-sizing: border-box; width: 40px; height: 40px; border-radius: 50%; display: grid; place-items: center; cursor: pointer;
      color: var(--WDS-content-deemphasized, rgba(255,255,255,.6)); transition: background-color .12s ease, color .12s ease; }
    .wl-rail-btn:hover { background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); color: var(--WDS-content-default, #fafafa); }
    .wl-rail-btn[aria-pressed="true"] { background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); color: var(--WDS-content-default, #fafafa); }
    .wl-rail-btn.wl-presenting { color: var(--WDS-accent, #21c063); box-shadow: inset 0 0 0 2px var(--WDS-accent, #21c063); }
    .wl-toast { position: fixed; z-index: 2147483001; left: 50%; bottom: 24px; transform: translateX(-50%); display: flex; align-items: center; gap: 12px;
      padding: 10px 14px; border-radius: 12px; background: var(--WDS-surface-elevated-default, #1d1f1f); color: var(--WDS-content-default, #fafafa);
      box-shadow: 0 10px 30px rgba(0,0,0,.45); font: 14px/1.4 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; animation: wl-fade .15s ease; }
    .wl-rail-btn:focus-visible { outline: 2px solid var(--WDS-accent, #21c063); outline-offset: 1px; }
    .wl-rail-btn svg { width: 22px; height: 22px; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }

    .wl-backdrop { position: fixed; inset: 0; z-index: 2147483000; background: rgba(0,0,0,.45); display: grid; place-items: center;
      font: 14px/1.4 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; animation: wl-fade .12s ease; }
    @keyframes wl-fade { from { opacity: 0 } }
    .wl-dialog { width: min(440px, calc(100vw - 32px)); max-height: calc(100vh - 48px); overflow: auto; border-radius: 16px; padding: 20px 22px 18px;
      background: var(--WDS-surface-elevated-default, #1d1f1f); color: var(--WDS-content-default, #fafafa); box-shadow: 0 18px 50px rgba(0,0,0,.5); }
    .wl-dialog h2 { margin: 0; font-size: 17px; font-weight: 600; }
    .wl-head { display: flex; align-items: center; justify-content: space-between; margin-bottom: 14px; }
    .wl-x { all: unset; cursor: pointer; width: 32px; height: 32px; border-radius: 50%; display: grid; place-items: center; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-x:hover { background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); }
    .wl-x svg { width: 18px; height: 18px; stroke: currentColor; stroke-width: 2; fill: none; stroke-linecap: round; }
    .wl-section { margin: 16px 0 6px; font-size: 12px; letter-spacing: .04em; text-transform: uppercase; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-row { display: flex; align-items: center; gap: 12px; min-height: 40px; padding: 2px 0; }
    .wl-row > .wl-label { flex: 1; min-width: 0; }
    .wl-label small { display: block; color: var(--WDS-content-deemphasized, #aaa); font-size: 12px; }
    .wl-switch { appearance: none; margin: 0; width: 38px; height: 22px; border-radius: 11px; position: relative; cursor: pointer; flex: none;
      background: var(--WDS-surface-pressed, rgba(255,255,255,.2)); transition: background-color .15s ease; }
    .wl-switch::after { content: ""; position: absolute; top: 3px; left: 3px; width: 16px; height: 16px; border-radius: 50%; background: #fff; transition: transform .15s ease; }
    .wl-switch:checked { background: var(--WDS-accent, #21c063); }
    .wl-switch:checked::after { transform: translateX(16px); }
    .wl-switch:focus-visible, .wl-btn:focus-visible, .wl-range:focus-visible { outline: 2px solid var(--WDS-accent, #21c063); outline-offset: 2px; }
    .wl-range { flex: 1; accent-color: var(--WDS-accent, #21c063); }
    .wl-value { width: 44px; text-align: right; font-variant-numeric: tabular-nums; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-dim { opacity: .45; pointer-events: none; }
    .wl-color { width: 34px; height: 26px; padding: 0; border: 1px solid var(--WDS-surface-pressed, rgba(255,255,255,.2)); border-radius: 6px; background: none; cursor: pointer; flex: none; }
    .wl-color::-webkit-color-swatch-wrapper { padding: 2px; } .wl-color::-webkit-color-swatch { border: none; border-radius: 4px; }
    .wl-hex { width: 64px; font-variant-numeric: tabular-nums; font-size: 12px; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-btn { all: unset; box-sizing: border-box; cursor: pointer; padding: 6px 12px; border-radius: 999px; font-size: 13px;
      background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); color: var(--WDS-content-default, #fafafa); }
    .wl-btn:hover { background: var(--WDS-surface-pressed, rgba(255,255,255,.2)); }
    .wl-btn.wl-icon { padding: 4px 8px; }
    .wl-presets { display: flex; flex-wrap: wrap; gap: 8px; }
    .wl-hint { margin-top: 14px; font-size: 12px; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-kbd { font: 11px/1 ui-monospace, Consolas, monospace; padding: 2px 5px; border-radius: 4px; background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); }
    @media (prefers-reduced-motion: reduce) { .wl-backdrop, .wl-switch, .wl-switch::after, .wl-rail-btn { animation: none; transition: none; } }
  `;

  function styleElement(id, text) {
    let el = document.getElementById(id);
    if (!el) {
      el = document.createElement("style");
      el.id = id;
      (document.head || document.documentElement).appendChild(el);
    }
    if (el.textContent !== text) el.textContent = text;
    return el;
  }

  function themeCss() {
    if (!state.theme.enabled) return "";
    const decl = [];
    for (const slot of SLOTS) {
      const c = state.theme.colors[slot.id];
      if (!c || !HEX.test(c)) continue;
      for (const v of slot.vars) decl.push(`${v}: ${c} !important;`);
      if (slot.id === "accent") {
        decl.push(`--WDS-accent-deemphasized: color-mix(in srgb, ${c} 28%, #000) !important;`);
        decl.push(`--WDS-components-filter-surface-selected: color-mix(in srgb, ${c} 28%, #000) !important;`);
        decl.push(`--WDS-accent-emphasized: color-mix(in srgb, ${c} 35%, #fff) !important;`);
      }
    }
    // As variáveis do tema ficam no <html>; !important vence a definição original.
    return decl.length ? `html:root { ${decl.join(" ")} }` : "";
  }

  // ---------------------------------------------------- aplicar o estado
  function applyState() {
    const root = document.documentElement;
    if (!root) return;
    const b = state.blur;
    const kinds = presenting ? ["names", "messages", "photos"] : b.enabled ? ["names", "messages", "photos"].filter((k) => b[k]) : [];
    if (kinds.length) root.setAttribute("data-wl-blur", kinds.join(" "));
    else root.removeAttribute("data-wl-blur");
    root.toggleAttribute("data-wl-hover", b.revealOnHover && !presenting);
    root.style.setProperty("--wl-blur", Math.max(b.intensity, presenting ? 10 : 0) + "px");
    const width = state[widthKey()];
    if (width > 0) {
      root.setAttribute("data-wl-sidewidth", "");
      root.style.setProperty("--wl-side-w", width + "px");
    } else {
      root.removeAttribute("data-wl-sidewidth");
      root.style.removeProperty("--wl-side-w");
    }
    styleElement("wl-ui-css", STATIC_CSS);
    styleElement("wl-theme-css", themeCss());
    syncRail();
  }

  // Maximizada, a janela guarda uma largura própria para a lista.
  function isMaximized() {
    return window.outerWidth >= screen.availWidth && window.outerHeight >= screen.availHeight;
  }
  function widthKey() {
    return isMaximized() ? "sidebarWidthMax" : "sidebarWidth";
  }

  function setSidebarWidth(width) {
    state[widthKey()] = width;
    applyState();
    placeResizer();
  }

  // --------------------------------------------------------- DOM helpers
  const SVG_NS = "http://www.w3.org/2000/svg";
  function icon(paths) {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    for (const d of paths) {
      const p = document.createElementNS(SVG_NS, "path");
      p.setAttribute("d", d);
      svg.appendChild(p);
    }
    return svg;
  }
  const ICONS = {
    // Olho cortado.
    blur: ["M3 3l18 18", "M10.6 5.1A9.8 9.8 0 0 1 12 5c5.5 0 9 5.5 9.5 7-.3.9-1.4 2.8-3.2 4.3", "M6.3 6.4C4.2 7.8 2.9 10 2.5 12c.6 1.6 4 7 9.5 7 1.7 0 3.2-.5 4.5-1.2", "M9.9 9.9a3 3 0 0 0 4.2 4.2"],
    // Paleta.
    palette: ["M12 3a9 9 0 1 0 0 18c1.1 0 1.8-.8 1.8-1.8 0-.5-.2-.9-.5-1.2-.3-.3-.5-.8-.5-1.2 0-1 .8-1.8 1.8-1.8H17a4 4 0 0 0 4-4C21 6.6 17 3 12 3z", "M7.5 11.5h.01", "M10 7.5h.01", "M14.5 7.5h.01", "M17 11h.01"],
    close: ["M6 6l12 12", "M18 6L6 18"],
    reset: ["M4 4v5h5", "M4.5 9A8 8 0 1 1 4 13"],
  };

  function h(tag, props, ...children) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(props || {})) {
      if (k === "class") el.className = v;
      else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
      else if (k === "checked" || k === "value") el[k] = v;
      else el.setAttribute(k, v);
    }
    for (const c of children) if (c != null) el.append(c);
    return el;
  }

  // ---------------------------------------------- barra de ícones (rail)
  const NAV_BTN = "button[data-navbar-item]";

  /** Sobe do botão até o item que é filho direto da lista de ícones. */
  function railItem(button) {
    let item = button;
    while (item.parentElement && item.parentElement.querySelectorAll(NAV_BTN).length < 2) item = item.parentElement;
    return item.parentElement ? item : null;
  }

  function railButton(id, label, paths, onClick) {
    const btn = h("button", { type: "button", class: "wl-rail-btn", title: label, "aria-label": label, onclick: onClick }, icon(paths));
    return h("div", { class: "wl-rail-item", "data-wl-rail": id }, btn);
  }

  function ensureRail() {
    const primary = document.querySelector('[data-testid="navbar-primary-section"]');
    if (primary && !document.querySelector('[data-wl-rail="blur"]')) {
      const meta = primary.querySelector(NAV_BTN + '[aria-label="Meta AI"]');
      const buttons = primary.querySelectorAll(NAV_BTN);
      const anchor = railItem(meta || buttons[buttons.length - 1] || primary);
      if (anchor) anchor.after(railButton("blur", "Desfoque de privacidade", ICONS.blur, openBlurDialog));
    }
    const footer = document.querySelector('[data-testid="navbar-footer-section"]');
    if (footer && !document.querySelector('[data-wl-rail="settings"]')) {
      const first = railItem(footer.querySelector(NAV_BTN) || footer);
      if (first) first.before(railButton("settings", "Configurações do WhatsApp Lite", ICONS.palette, openSettingsDialog));
    }
  }

  function syncRail() {
    const blurBtn = document.querySelector('[data-wl-rail="blur"] button');
    if (blurBtn) {
      const on = state.blur.enabled && (state.blur.names || state.blur.messages || state.blur.photos);
      blurBtn.setAttribute("aria-pressed", String(on || presenting));
      blurBtn.classList.toggle("wl-presenting", presenting);
    }
  }

  /** Marca o painel da lista: o ancestral de #side que é irmão da barra de ícones. */
  function markPane() {
    const side = document.getElementById("side");
    const rail = document.querySelector('header[data-testid="chatlist-header"]');
    if (!side || !rail || !rail.parentElement) return;
    let pane = side;
    while (pane.parentElement && pane.parentElement !== rail.parentElement) pane = pane.parentElement;
    if (!pane.parentElement || pane.hasAttribute("data-wl-pane")) return;
    for (const old of document.querySelectorAll("[data-wl-pane]")) old.removeAttribute("data-wl-pane");
    pane.setAttribute("data-wl-pane", "");
  }

  // Alça de redimensionar: fica no <body>, fora da árvore do React, e é
  // posicionada sobre a borda direita do painel.
  let resizer = null;
  let dragging = false;
  const MIN_W = 200;
  function maxWidth() {
    const rail = document.querySelector('header[data-testid="chatlist-header"]');
    const railW = rail ? rail.getBoundingClientRect().width : 64;
    return Math.max(MIN_W, window.innerWidth - railW - 320);
  }
  function ensureResizer() {
    if (resizer && resizer.isConnected) return;
    resizer = h("div", { class: "wl-resizer", role: "separator", "aria-orientation": "vertical", "aria-label": "Largura da lista de conversas",
      title: "Arraste para ajustar a largura. Duplo clique volta ao padrão." });
    resizer.addEventListener("pointerdown", (e) => {
      const pane = document.querySelector("[data-wl-pane]");
      if (e.button !== 0 || !pane) return;
      e.preventDefault();
      dragging = true;
      const left = pane.getBoundingClientRect().left;
      resizer.setPointerCapture(e.pointerId);
      resizer.classList.add("wl-dragging");
      document.documentElement.classList.add("wl-resizing");
      const move = (ev) => setSidebarWidth(Math.round(Math.min(maxWidth(), Math.max(MIN_W, ev.clientX - left))));
      const end = () => {
        dragging = false;
        resizer.classList.remove("wl-dragging");
        document.documentElement.classList.remove("wl-resizing");
        resizer.removeEventListener("pointermove", move);
        save();
      };
      resizer.addEventListener("pointermove", move);
      resizer.addEventListener("pointerup", end, { once: true });
      resizer.addEventListener("pointercancel", end, { once: true });
    });
    resizer.addEventListener("dblclick", () => { setSidebarWidth(0); save(); });
    document.body.appendChild(resizer);
  }
  function placeResizer() {
    if (!resizer) return;
    const pane = document.querySelector("[data-wl-pane]");
    const r = pane && pane.getBoundingClientRect();
    if (!r || r.width < 1 || openDialog) { resizer.style.display = "none"; return; }
    resizer.style.display = "block";
    resizer.style.left = r.right + "px";
    resizer.style.top = r.top + "px";
    resizer.style.height = r.height + "px";
  }

  // ------------------------------------------------------------- modais
  let openDialog = null;
  function closeDialog() {
    if (openDialog) {
      openDialog.backdrop.remove();
      if (openDialog.returnFocus && openDialog.returnFocus.isConnected) openDialog.returnFocus.focus();
      openDialog = null;
      placeResizer();
    }
  }

  function showDialog(title, body) {
    closeDialog();
    const close = h("button", { type: "button", class: "wl-x", "aria-label": "Fechar", onclick: closeDialog }, icon(ICONS.close));
    const heading = h("h2", { id: "wl-dialog-title" }, title);
    const dialog = h("div", { class: "wl-dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "wl-dialog-title" }, h("div", { class: "wl-head" }, heading, close), ...body);
    const backdrop = h("div", { class: "wl-backdrop", onmousedown: (e) => { if (e.target === backdrop) closeDialog(); } }, dialog);
    // As teclas digitadas no modal não devem chegar aos atalhos do WhatsApp.
    backdrop.addEventListener("keydown", (e) => {
      if (e.key === "Escape") { e.preventDefault(); closeDialog(); }
      e.stopPropagation();
    });
    document.body.appendChild(backdrop);
    openDialog = { backdrop, returnFocus: document.activeElement };
    placeResizer();
    close.focus();
  }

  function switchRow(label, hint, checked, onChange) {
    const input = h("input", { type: "checkbox", role: "switch", class: "wl-switch", checked, onchange: (e) => onChange(e.target.checked) });
    const text = h("span", { class: "wl-label" }, label, hint ? h("small", {}, hint) : null);
    return h("label", { class: "wl-row" }, text, input);
  }

  function openBlurDialog() {
    const b = state.blur;
    const update = (change) => { change(); applyState(); save(); refresh(); };
    const options = h("div", {},
      switchRow("Nomes dos contatos", "Lista, cabeçalho da conversa e status", b.names, (v) => update(() => (b.names = v))),
      switchRow("Mensagens", "Texto das mensagens e prévias na lista", b.messages, (v) => update(() => (b.messages = v))),
      switchRow("Fotos", "Fotos de perfil, imagens e vídeos", b.photos, (v) => update(() => (b.photos = v))),
      h("div", { class: "wl-section" }, "Ajustes"),
      (() => {
        const value = h("span", { class: "wl-value" }, b.intensity + " px");
        const range = h("input", { type: "range", class: "wl-range", min: "2", max: "24", step: "1", value: String(b.intensity), "aria-label": "Intensidade do desfoque",
          oninput: (e) => { b.intensity = Number(e.target.value); value.textContent = b.intensity + " px"; applyState(); save(); } });
        return h("div", { class: "wl-row" }, h("span", { class: "wl-label" }, "Intensidade"), range, value);
      })(),
      switchRow("Revelar ao passar o mouse", null, b.revealOnHover, (v) => update(() => (b.revealOnHover = v))),
    );
    const refresh = () => options.classList.toggle("wl-dim", !b.enabled);
    refresh();
    showDialog("Desfoque de privacidade", [
      switchRow("Desfoque ativado", h("span", {}, "Liga e desliga tudo de uma vez: ", h("span", { class: "wl-kbd" }, "Ctrl+Shift+X")), b.enabled, (v) => update(() => (b.enabled = v))),
      h("div", { class: "wl-section" }, "O que desfocar (combine à vontade)"),
      options,
    ]);
  }

  /** Cor atual de uma área, convertida para #rrggbb para o seletor de cor. */
  function currentColor(slot) {
    if (state.theme.colors[slot.id]) return state.theme.colors[slot.id];
    const raw = getComputedStyle(document.documentElement).getPropertyValue(slot.vars[0]).trim();
    const probe = h("span", { style: "display:none" });
    document.body.appendChild(probe);
    probe.style.color = raw;
    const m = getComputedStyle(probe).color.match(/\d+(\.\d+)?/g);
    probe.remove();
    if (!m || m.length < 3) return "#808080";
    return "#" + m.slice(0, 3).map((n) => Math.round(Number(n)).toString(16).padStart(2, "0")).join("");
  }

  function openSettingsDialog() {
    const t = state.theme;
    const rows = h("div", {});
    const commit = () => { applyState(); save(); };
    const renderRows = () => {
      rows.replaceChildren(...SLOTS.map((slot) => {
        const custom = !!t.colors[slot.id];
        const hex = h("span", { class: "wl-hex" }, custom ? t.colors[slot.id] : "padrão");
        const input = h("input", { type: "color", class: "wl-color", value: currentColor(slot), "aria-label": slot.label,
          oninput: (e) => { t.colors[slot.id] = e.target.value.toLowerCase(); hex.textContent = t.colors[slot.id]; if (!t.enabled) { t.enabled = true; enabled.checked = true; refresh(); } commit(); } });
        const reset = h("button", { type: "button", class: "wl-btn wl-icon", title: "Voltar ao padrão", "aria-label": "Voltar " + slot.label + " ao padrão",
          onclick: () => { delete t.colors[slot.id]; commit(); renderRows(); } }, icon(ICONS.reset));
        reset.firstChild.setAttribute("style", "width:14px;height:14px;stroke:currentColor;stroke-width:2;fill:none");
        if (!custom) reset.style.visibility = "hidden";
        return h("div", { class: "wl-row" }, h("span", { class: "wl-label" }, slot.label), hex, input, reset);
      }));
    };
    const enabledRow = switchRow("Usar tema personalizado", "Desligado, volta o tema do WhatsApp", t.enabled, (v) => { t.enabled = v; commit(); refresh(); });
    const enabled = enabledRow.querySelector("input");
    const editor = h("div", {},
      h("div", { class: "wl-section" }, "Temas prontos"),
      h("div", { class: "wl-presets" },
        ...PRESETS.map((p) => h("button", { type: "button", class: "wl-btn", onclick: () => { t.colors = { ...p.colors }; commit(); renderRows(); } }, p.name)),
        h("button", { type: "button", class: "wl-btn", onclick: () => { t.colors = {}; commit(); renderRows(); } }, "Restaurar tudo"),
      ),
      h("div", { class: "wl-section" }, "Cores"),
      rows,
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Compartilhar tema", h("small", {}, "Salva as cores num arquivo .json ou carrega um.")),
        h("button", { type: "button", class: "wl-btn", onclick: exportTheme }, "Exportar"),
        h("button", { type: "button", class: "wl-btn", onclick: () => importTheme(() => { enabled.checked = t.enabled; refresh(); renderRows(); }) }, "Importar")),
    );
    const refresh = () => editor.classList.toggle("wl-dim", !t.enabled);
    renderRows();
    refresh();
    showDialog("Configurações do WhatsApp Lite", [
      h("div", { class: "wl-section" }, "Aparência"),
      enabledRow,
      editor,
      h("div", { class: "wl-section" }, "Janela"),
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Largura da lista de conversas", h("small", {}, "Arraste a borda direita da lista. Duplo clique na borda volta ao padrão.")),
        h("button", { type: "button", class: "wl-btn", onclick: () => { setSidebarWidth(0); save(); } }, "Padrão")),
      h("div", { class: "wl-section" }, "Sons"),
      switchRow("Silenciar sons de mensagens", "Recebidas e enviadas. Áudios e chamadas continuam normais.", sound.muteMessages, (v) => { sound.muteMessages = v; save(); }),
      switchRow("Silenciar toque de chamada", "A chamada ainda aparece e o áudio dela não muda.", sound.muteRingtone, (v) => { sound.muteRingtone = v; save(); }),
      h("div", { class: "wl-section" }, "Segurança"),
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Senha e bloqueio", h("small", {}, "Bloquear ao abrir ou após um tempo parado. Bloquear agora: ", h("span", { class: "wl-kbd" }, "Ctrl+Shift+L"))),
        h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("lockSettings"); } }, "Configurar")),
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Modo apresentação", h("small", {}, "Desfoca tudo de uma vez para compartilhar a tela: ", h("span", { class: "wl-kbd" }, "Ctrl+Shift+P"))),
        h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); togglePresenting(); } }, presenting ? "Desligar" : "Ligar")),
      h("div", { class: "wl-section" }, "Atualizações"),
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "WhatsApp Lite " + appVersion, h("small", {}, "Verifica sozinho ao abrir.")),
        h("button", { type: "button", class: "wl-btn", onclick: () => { send("checkUpdate"); toast("Verificando atualizações…"); } }, "Verificar agora")),
      h("p", { class: "wl-hint" }, "Tamanho do texto: ", h("span", { class: "wl-kbd" }, "Ctrl +"), " / ", h("span", { class: "wl-kbd" }, "Ctrl −"), " / ", h("span", { class: "wl-kbd" }, "Ctrl 0"),
        ". O zoom, o tamanho e a posição da janela e tudo o que está aqui são salvos e voltam ao abrir o app."),
    ]);
  }

  // ------------------------------------------------------------- eventos
  window.addEventListener("keydown", (e) => {
    if (!e.ctrlKey || !e.shiftKey || e.altKey || e.metaKey || e.repeat) return;
    if (e.code === "KeyX") {
      e.preventDefault(); e.stopPropagation();
      state.blur.enabled = !state.blur.enabled;
      applyState(); save();
    } else if (e.code === "KeyP") {
      e.preventDefault(); e.stopPropagation();
      togglePresenting();
    } else if (e.code === "KeyL") {
      e.preventDefault(); e.stopPropagation();
      send("lock");
    }
  }, true);

  window.addEventListener("resize", () => {
    applyState();
    if (state[widthKey()] > maxWidth()) setSidebarWidth(maxWidth());
    else placeResizer();
  });

  // ---------------------------------------- recursos chamados acima
  function togglePresenting() {
    presenting = !presenting;
    applyState();
    toast(presenting ? "Modo apresentação ligado: tudo desfocado (Ctrl+Shift+P desliga)" : "Modo apresentação desligado");
  }

  let toastEl = null;
  let toastTimer = 0;
  function toast(text, action, ms = 3500) {
    if (toastEl) toastEl.remove();
    clearTimeout(toastTimer);
    toastEl = h("div", { class: "wl-toast", role: "status" }, text, action || null);
    document.body.appendChild(toastEl);
    if (ms) toastTimer = setTimeout(() => { if (toastEl) toastEl.remove(); toastEl = null; }, ms);
  }

  function exportTheme() {
    const data = JSON.stringify({ whatsappLiteTheme: 1, colors: state.theme.colors }, null, 2);
    const a = h("a", { href: URL.createObjectURL(new Blob([data], { type: "application/json" })), download: "whatsapp-lite-tema.json" });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 5000);
    try { navigator.clipboard.writeText(data); } catch (_) {}
    toast("Tema exportado (arquivo baixado e copiado).");
  }

  function importTheme(done) {
    const input = h("input", { type: "file", accept: ".json,application/json" });
    input.addEventListener("change", async () => {
      const file = input.files && input.files[0];
      if (!file || file.size > 8192) return toast("Arquivo inválido.");
      try {
        const parsed = JSON.parse(await file.text());
        const colors = {};
        for (const slot of SLOTS) {
          const c = parsed && parsed.colors && parsed.colors[slot.id];
          if (typeof c === "string" && HEX.test(c)) colors[slot.id] = c.toLowerCase();
        }
        if (!Object.keys(colors).length) return toast("Nenhuma cor válida no arquivo.");
        state.theme.colors = colors;
        state.theme.enabled = true;
        applyState(); save(); done();
        toast("Tema importado.");
      } catch (_) {
        toast("Não foi possível ler o arquivo.");
      }
    });
    input.click();
  }

  // Mensagens do host (atualizações).
  if (webview) {
    webview.addEventListener("message", (e) => {
      const d = e.data;
      if (!d || d.wl !== "update") return;
      if (d.state === "available") {
        const btn = h("button", { type: "button", class: "wl-btn", onclick: () => { send("installUpdate"); toast("Baixando a atualização…", null, 0); } }, "Instalar agora");
        toast("Atualização " + String(d.version || "") + " disponível.", btn, 0);
      } else if (d.state === "none") toast("Você já está na versão mais recente.");
      else if (d.state === "installing") toast("Instalando a atualização " + String(d.version || "") + "… o app vai reiniciar.", null, 0);
      else if (d.state === "error") toast("Não foi possível verificar ou instalar a atualização.");
    });
  }

  // Um observador só, agrupado por quadro: repõe os botões e a marca do painel
  // quando o WhatsApp redesenha essas partes.
  let scheduled = false;
  function tick() {
    scheduled = false;
    ensureRail();
    markPane();
    syncRail();
    ensureResizer();
    if (!dragging) placeResizer();
  }
  function start() {
    applyState();
    tick();
    new MutationObserver(() => {
      if (!scheduled) { scheduled = true; requestAnimationFrame(tick); }
    }).observe(document.body, { childList: true, subtree: true });
  }

  applyState();
  if (document.body) start();
  else document.addEventListener("DOMContentLoaded", start, { once: true });
})
