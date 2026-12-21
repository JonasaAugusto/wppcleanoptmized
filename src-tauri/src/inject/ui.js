// Interface própria do WhatsApp Lite dentro da página: largura ajustável da
// lista de conversas, desfoque de privacidade, editor de cores do tema, fotos
// das outras contas na barra de ícones, o "Sincronizar" do menu ⋮ e o
// "Voltar" na tela do QR code de uma conta adicionada.
//
// Cada conta tem a sua janela com este mesmo script. O host repassa a todas
// as mudanças de preferência feitas em qualquer uma.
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

  // Clicar numa notificação traz a conta que a mostrou, mesmo escondida na
  // bandeja ou atrás de outra conta. Só acrescenta um ouvinte de clique.
  const NativeNotification = window.Notification;
  if (typeof NativeNotification === "function") {
    try {
      window.Notification = class Notification extends NativeNotification {
        constructor(title, options) {
          super(title, options);
          this.addEventListener("click", () => send("focus"));
        }
      };
    } catch (_) {}
  }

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
  /** Preferências vindas do host, normalizadas. */
  function readSettings(raw) {
    const s = raw && typeof raw === "object" ? raw : {};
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
  }
  const state = readSettings(initial);

  Object.assign(sound, state.sound);
  state.sound = sound;

  /** Preferências mudadas em outra conta (ou atualizadas depois de recarregar). */
  function adoptSettings(raw) {
    const next = readSettings(raw);
    Object.assign(sound, next.sound);
    next.sound = sound;
    Object.assign(state, next);
    applyState();
  }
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
  function send(wl, extra) {
    try {
      if (post) post(JSON.stringify({ ...extra, wl }));
    } catch (_) {}
  }

  // ------------------------------------------------------------------- CSS
  // Bloco da mensagem citada numa resposta e a barra "respondendo a" acima da
  // caixa de digitar. Numa resposta de texto o bloco fica dentro do texto do
  // balão e já sai desfocado com ele; numa resposta de áudio, figurinha ou
  // mídia sem legenda só a prévia era desfocada e o nome do contato citado
  // ficava à mostra.
  const QUOTE = '[data-testid~="quoted-message"]';
  const NAME_SEL = [
    '[data-testid="cell-frame-title"]', '[data-testid="conversation-info-header-chat-title-name"]', '[data-testid="chat-subtitle"]',
    // Autor: o contato da mensagem citada e o remetente nos grupos. A linha
    // inteira leva junto o número ou "~ nome" que aparece ao lado.
    'div:has(> [data-testid~="author"])', '[data-testid~="author"]:not(div > *)',
    // Cartão de contato enviado, nome no visualizador de status e nome e
    // telefone nos dados do contato.
    '#main :is([data-testid*="vcard"], [data-testid*="contact-card"]) [dir="auto"]:not([data-testid~="msg-meta"] *)',
    '[data-testid="status-player-contact-name"]',
    '[data-testid="chat-info-drawer"] :is(span.selectable-text, [data-testid~="contact-info-subtitle"])',
  ].join(", ");
  const MSG_SEL = [
    '[data-testid="cell-frame-secondary"]',
    `#main :is([data-pre-plain-text], .copyable-text):not(header *, footer *, .copyable-text *, ${QUOTE} *)`,
    // O bloco citado inteiro (nome, ícone, prévia e miniatura), quando não
    // está dentro de um texto que já sai desfocado.
    `#main ${QUOTE}:not(header *, footer *, [data-pre-plain-text] *, .copyable-text *, ${QUOTE} *)`,
    // Barra "respondendo a": o bloco mais externo com "quote" no testid, nunca
    // a caixa de digitar.
    '#main footer [data-testid*="quote"]:not(:has([contenteditable]), [contenteditable] *, [data-testid*="quote"]:not(:has([contenteditable])) *)',
  ].join(", ");
  // Avatares com anel de status são <svg><image>. A barra de ícones fica de
  // fora (o ícone do Meta AI também é uma imagem). A miniatura da mensagem
  // citada é um fundo (background-image), não um <img>.
  const PHOTO_SEL = [
    ':is(#pane-side, #main, [data-testid="drawer-right"], [data-testid="drawer-left"]) :is(img:not(.emoji, [data-plain-text]), video, svg:has(image))',
    `#main ${QUOTE} [style*="background-image"][style*="url("]`,
  ].join(", ");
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
    html[data-wl-blur~="photos"] :is(${PHOTO_SEL}) { ${BLUR_RULE} }
    ${REVEAL(NAME_SEL)}
    ${REVEAL(MSG_SEL)}
    ${REVEAL(PHOTO_SEL)}
    /* Nome ou foto dentro de algo que já sai desfocado (o nome na mensagem
       citada, por exemplo) não leva um segundo desfoque por cima. */
    html[data-wl-blur~="messages"] :is(${MSG_SEL}) :is(${NAME_SEL}, ${PHOTO_SEL}) { filter: none !important; }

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
    .wl-text { margin: 0 0 10px; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
    .wl-btn.wl-primary { background: var(--WDS-accent, #21c063); color: #0a0a0a; font-weight: 600; }
    .wl-btn.wl-primary:hover { background: var(--WDS-accent-emphasized, var(--WDS-accent, #21c063)); }

    /* Contas: botão +WhatsApp na cor de destaque do tema e as fotos das outras contas. */
    .wl-accounts { display: flex; flex-direction: column; align-items: center; gap: 6px; flex: none; }
    .wl-acct-list { display: flex; flex-direction: column; align-items: center; gap: 6px; max-height: 40vh; overflow-y: auto; scrollbar-width: none; }
    .wl-acct-list:empty { display: none; }
    .wl-rail-btn.wl-add-wa, .wl-rail-btn.wl-add-wa:hover { color: var(--WDS-accent, #21c063); }
    .wl-add-wa svg .wl-fill { fill: currentColor; stroke: none; }
    .wl-add-wa svg .wl-plus-bg { fill: currentColor; stroke: var(--WDS-components-surface-nav-bar, #1d1f1f); stroke-width: 1.6; }
    .wl-add-wa svg .wl-plus { stroke: var(--WDS-components-surface-nav-bar, #1d1f1f); stroke-width: 1.8; }
    .wl-acct { position: relative; }
    .wl-acct img, .wl-acct-n { width: 28px; height: 28px; border-radius: 50%; object-fit: cover; display: grid; place-items: center; }
    .wl-acct-n { background: color-mix(in srgb, var(--WDS-accent, #21c063) 30%, transparent); color: var(--WDS-content-default, #fafafa);
      font: 600 12px/1 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; }
    .wl-acct-badge { position: absolute; top: 0; right: 0; min-width: 16px; height: 16px; padding: 0 4px; box-sizing: border-box; border-radius: 8px;
      background: var(--WDS-accent, #21c063); color: #0a0a0a; font: 600 10px/16px "Segoe UI", system-ui, sans-serif; text-align: center;
      box-shadow: 0 0 0 2px var(--WDS-components-surface-nav-bar, #1d1f1f); }
    html[data-wl-blur~="photos"] .wl-acct img { ${BLUR_RULE} }
    html[data-wl-hover] .wl-acct:hover img { filter: none !important; }

    /* Sincronizar: ícone do item no menu ⋮ e indicador de progresso. */
    .wl-sync-icon { fill: none !important; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
    .wl-menu-item { display: flex; align-items: center; gap: 14px; padding: 0 20px; height: 40px; cursor: pointer; list-style: none;
      color: var(--WDS-content-default, #fafafa); font: 14.5px/1 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; }
    .wl-menu-item:hover { background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); }
    .wl-menu-item svg { width: 20px; height: 20px; }
    /* Atualização: notas da versão e barra de progresso (div, não <progress>:
       o Sincronizar usa o <progress> do WhatsApp para saber se terminou). */
    .wl-notes { white-space: pre-line; margin: 0 0 12px; padding: 10px 12px; border-radius: 10px; font-size: 13px;
      background: var(--WDS-surface-highlight, rgba(255,255,255,.06)); }
    .wl-error { margin: 0 0 10px; color: var(--WDS-content-critical, #fb5061); }
    .wl-bar { height: 6px; margin: 6px 0 4px; border-radius: 3px; overflow: hidden; background: var(--WDS-surface-pressed, rgba(255,255,255,.2)); }
    /* Voltar na tela do QR code: na linha do logo do WhatsApp, à direita, que
       fica vazia em qualquer tamanho de janela (o cartão do QR code é
       centralizado e, em janela baixa ou estreita, sobe até perto do topo).
       Absoluto, não fixo: se a página rolar, ele rola junto e não flutua sobre
       o QR code. Verde fixo do WhatsApp, e não o destaque do tema: o login é
       claro ou escuro conforme o sistema, e um destaque claro sumiria nele. */
    .wl-back { all: unset; box-sizing: border-box; position: absolute; z-index: 2147482500; top: 6px; right: 24px; display: inline-flex; align-items: center; gap: 8px;
      height: 32px; padding: 0 16px 0 10px; border-radius: 999px; cursor: pointer; background: #21c063; color: #0a0a0a;
      font: 600 15px/1 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; box-shadow: 0 2px 8px rgba(0,0,0,.2);
      transition: filter .12s ease, transform .12s ease; animation: wl-fade .15s ease; }
    .wl-back:hover { filter: brightness(1.08); }
    .wl-back:active { transform: translateY(1px); }
    .wl-back:focus-visible { box-shadow: 0 0 0 2px #fff, 0 0 0 4px #0a0a0a; }
    .wl-back:disabled { opacity: .6; cursor: progress; }
    .wl-back svg { width: 20px; height: 20px; flex: none; fill: none; stroke: currentColor; stroke-width: 2.2; stroke-linecap: round; stroke-linejoin: round; }
    .wl-bar > span { display: block; height: 100%; border-radius: 3px; background: var(--WDS-accent, #21c063); transition: width .2s ease; }
    .wl-bar.wl-indet > span { width: 30%; animation: wl-indet 1.2s ease-in-out infinite; }
    @keyframes wl-indet { from { transform: translateX(-100%) } to { transform: translateX(340%) } }
    .wl-spin { width: 14px; height: 14px; flex: none; border-radius: 50%; border: 2px solid currentColor; border-right-color: transparent; animation: wl-rot .8s linear infinite; }
    @keyframes wl-rot { to { transform: rotate(360deg) } }
    @media (prefers-reduced-motion: reduce) { .wl-backdrop, .wl-switch, .wl-switch::after, .wl-rail-btn, .wl-back { animation: none; transition: none; } .wl-spin { animation-duration: 2.4s; } }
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
    // Duas setas em círculo.
    sync: ["M20 11a8 8 0 0 0-14.3-4.9L4 8", "M4 3.5V8h4.5", "M4 13a8 8 0 0 0 14.3 4.9L20 16", "M20 20.5V16h-4.5"],
    // Seta para a esquerda.
    back: ["M19 12H5", "M11 6l-6 6 6 6"],
  };

  /** Balão do WhatsApp com o fone, e um "+" no canto: abrir mais uma conta. */
  function addAccountIcon() {
    const svg = icon(["M11.6 3.6a8.2 8.2 0 0 0-7 12.4L3.4 20.4l4.5-1.2a8.2 8.2 0 0 0 11.8-5.3"]);
    const part = (tag, attrs) => {
      const el = document.createElementNS(SVG_NS, tag);
      for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
      svg.appendChild(el);
    };
    // Fone (o mesmo desenho do ícone de telefone, reduzido para dentro do balão).
    part("path", { class: "wl-fill", transform: "translate(7.4 7.4) scale(.36)",
      d: "M6.62 10.79c1.44 2.83 3.76 5.14 6.59 6.59l2.2-2.2c.27-.27.67-.36 1.02-.24 1.12.37 2.33.57 3.57.57.55 0 1 .45 1 1V20c0 .55-.45 1-1 1-9.39 0-17-7.61-17-17 0-.55.45-1 1-1h3.5c.55 0 1 .45 1 1 0 1.25.2 2.45.57 3.57.11.35.03.74-.25 1.02l-2.2 2.2z" });
    part("circle", { class: "wl-plus-bg", cx: "18", cy: "6", r: "5" });
    part("path", { class: "wl-plus", d: "M18 3.6v4.8M15.6 6h4.8" });
    return svg;
  }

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

  // ------------------------------------------------------------- contas
  // O host manda a lista de contas; esta janela é a `self`. As fotos das
  // outras ficam entre a galeria e a foto de perfil desta conta.
  let accounts = { self: "", list: [], back: "" };
  let photoSent = "";

  function readAccounts(d) {
    const list = Array.isArray(d.list) ? d.list : [];
    return {
      self: String(d.self || ""),
      list: list.map((a) => ({
        id: String(a.id || ""),
        n: Number(a.n) || 0,
        photo: typeof a.photo === "string" && a.photo.startsWith("https://") ? a.photo : "",
        unread: Math.max(0, Number(a.unread) || 0),
        fresh: a.fresh === true,
      })),
      // Conta para onde o "Voltar" do QR code leva; vazio = sem botão.
      back: typeof d.back === "string" ? d.back : "",
    };
  }

  const unreadText = (n) => (n === 1 ? "1 não lida" : n + " não lidas");

  /** Item da barra que tem a foto de perfil desta conta (o último do rodapé). */
  function profileItem(footer) {
    const items = [...footer.querySelectorAll('button, [role="button"]')].filter((b) => !b.closest("[data-wl-rail]"));
    const last = items[items.length - 1];
    if (!last) return null;
    // Sobe até ficar ao lado do nosso botão de paleta, que já está na lista.
    const palette = footer.querySelector('[data-wl-rail="settings"]');
    if (palette && palette.parentElement) {
      let item = last;
      while (item.parentElement && item.parentElement !== palette.parentElement) item = item.parentElement;
      if (item.parentElement) return item;
    }
    return railItem(last);
  }

  function ensureAccounts() {
    const footer = document.querySelector('[data-testid="navbar-footer-section"]');
    if (!footer) return;
    const profile = profileItem(footer);
    const img = profile && profile.querySelector("img");
    const src = (img && (img.currentSrc || img.src)) || "";
    if (src.startsWith("https://") && src !== photoSent) {
      photoSent = src;
      send("accountPhoto", { photo: src });
    }
    if (!profile || document.querySelector('[data-wl-rail="accounts"]')) return;
    const add = h("button", { type: "button", class: "wl-rail-btn wl-add-wa", title: "Adicionar outra conta do WhatsApp", "aria-label": "Adicionar outra conta do WhatsApp",
      onclick: () => send("addAccount") }, addAccountIcon());
    profile.before(h("div", { class: "wl-accounts", "data-wl-rail": "accounts" }, h("div", { class: "wl-rail-item" }, add), h("div", { class: "wl-acct-list" })));
    renderAccounts();
  }

  function renderAccounts() {
    const box = document.querySelector('[data-wl-rail="accounts"] .wl-acct-list');
    if (!box) return;
    box.replaceChildren(...accounts.list.filter((a) => a.id !== accounts.self).map((a) => {
      const label = "Conta " + a.n + (a.unread ? ": " + unreadText(a.unread) : "");
      const number = h("span", { class: "wl-acct-n", "aria-hidden": "true" }, String(a.n));
      const pic = a.photo ? h("img", { src: a.photo, alt: "", draggable: "false", referrerpolicy: "no-referrer", onerror: () => pic.replaceWith(number) }) : number;
      const btn = h("button", { type: "button", class: "wl-rail-btn wl-acct", title: label + "\nClique para abrir. Botão direito: opções.", "aria-label": label,
        onclick: () => send("switchAccount", { id: a.id }),
        oncontextmenu: (e) => { e.preventDefault(); openAccountDialog(a); } },
        pic, a.unread ? h("span", { class: "wl-acct-badge", "aria-hidden": "true" }, a.unread > 99 ? "99+" : String(a.unread)) : null);
      return h("div", { class: "wl-rail-item" }, btn);
    }));
  }

  function openAccountDialog(a) {
    const isSelf = a.id === accounts.self;
    const main = a.id === "main";
    showDialog("Conta " + a.n, [
      h("p", { class: "wl-text" }, main
        ? "Conta principal. Para sair dela, use ⋮ > Desconectar dentro da própria conta."
        : "Remover apaga a sessão desta conta neste computador; as outras contas não mudam. Para o celular também tirar este computador da lista de aparelhos conectados, antes use ⋮ > Desconectar dentro da conta."),
      h("div", { class: "wl-actions" },
        main ? null : h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("removeAccount", { id: a.id }); } }, "Remover deste computador"),
        isSelf ? null : h("button", { type: "button", class: "wl-btn wl-primary", onclick: () => { closeDialog(); send("switchAccount", { id: a.id }); } }, "Abrir")),
    ]);
  }

  // --------------------------------------- "Voltar" na tela do QR code
  // Conta extra parada no QR code (acabou de ser adicionada, ou foi
  // desconectada pelo celular). O host diz para qual conta o botão leva
  // (`back`, vazio na principal e com uma conta só) e decide o resto: a conta
  // que nunca foi vinculada sai e tem a sessão apagada; uma já vinculada só
  // fica para trás, ainda na barra.
  const QR_SEL = '[data-testid="link-device-qr-code"]';
  // Conta logada: barra de ícones ou lista de conversas na tela.
  const LINKED_SEL = '[data-testid="navbar-footer-section"], [data-testid="navbar-primary-section"], #side, #pane-side';
  let linkedSent = false;
  let backBtn = null;
  let backTimer = 0;

  const backShown = () => !!(backBtn && backBtn.isConnected);

  function goBack() {
    if (!backBtn || backBtn.disabled) return;
    backBtn.disabled = true;
    send("accountBack");
    // Se o host não trocar de conta (app bloqueado, por exemplo), o botão volta.
    clearTimeout(backTimer);
    backTimer = setTimeout(() => { if (backBtn) backBtn.disabled = false; }, 3000);
  }

  // Avisa o host, uma vez por carga, que a conta está logada (deixa de ser
  // "conta nova"). Também chamada direto pelo observador: com a janela
  // escondida o requestAnimationFrame do tick() fica parado.
  function checkLinked() {
    const linked = !!document.querySelector(LINKED_SEL);
    if (linked && !linkedSent) {
      linkedSent = true;
      send("accountLinked");
    }
    return linked;
  }

  function ensureBack() {
    const linked = checkLinked();
    const target = accounts.back ? accounts.list.find((a) => a.id === accounts.back) : null;
    const show = !!target && !linked && accounts.self !== "main" && !!document.querySelector(QR_SEL);
    if (!show) {
      if (backBtn) backBtn.remove();
      return;
    }
    const me = accounts.list.find((a) => a.id === accounts.self);
    const label = me && me.fresh
      ? "Voltar para a Conta " + target.n + " sem adicionar esta conta"
      : "Voltar para a Conta " + target.n + " (esta conta continua na barra)";
    if (!backBtn) backBtn = h("button", { type: "button", class: "wl-back", "data-wl-back": "", onclick: goBack }, icon(ICONS.back), h("span", {}, "Voltar"));
    if (backBtn.title !== label) {
      backBtn.title = label;
      backBtn.setAttribute("aria-label", label);
    }
    // Primeiro no <body>: é o primeiro item do Tab.
    if (!backBtn.isConnected) document.body.prepend(backBtn);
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
      // Aviso de atualização que chegou com outra janela do app aberta.
      setTimeout(showPendingUpdatePopup, 300);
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
      switchRow("Nomes dos contatos", "Lista, cabeçalho, status, grupos e citações", b.names, (v) => update(() => (b.names = v))),
      switchRow("Mensagens", "Texto, respostas citadas e prévias na lista", b.messages, (v) => update(() => (b.messages = v))),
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
      h("div", { class: "wl-section" }, "Contas"),
      ...accounts.list.map((a) => h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Conta " + a.n + (a.id === accounts.self ? " (esta)" : ""),
          h("small", {}, [a.id === "main" ? "Principal" : "", a.unread ? unreadText(a.unread) : ""].filter(Boolean).join(" · ") || null)),
        a.id === accounts.self ? null : h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("switchAccount", { id: a.id }); } }, "Abrir"),
        a.id === "main" ? null : h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("removeAccount", { id: a.id }); } }, "Remover"))),
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Adicionar conta", h("small", {}, "Mais um WhatsApp, com sessão separada. Também no botão + da barra de ícones.")),
        h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("addAccount"); } }, "Adicionar")),
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Sincronizar conversas", h("small", {}, "Recarrega esta conta sem sair dela. Também no menu ⋮ da lista de conversas.")),
        h("button", { type: "button", class: "wl-btn", onclick: openSyncDialog }, "Sincronizar")),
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
      (updateRowEl = updateRow()),
      h("p", { class: "wl-hint" }, "Tamanho do texto: ", h("span", { class: "wl-kbd" }, "Ctrl +"), " / ", h("span", { class: "wl-kbd" }, "Ctrl −"), " / ", h("span", { class: "wl-kbd" }, "Ctrl 0"),
        ". O zoom, o tamanho e a posição da janela e tudo o que está aqui são salvos e voltam ao abrir o app."),
    ]);
  }

  // ------------------------------------------------------------- eventos
  // Esc na tela do QR code = "Voltar", menos com um aviso aberto (do app ou
  // do WhatsApp, como o do ⓘ de "Continuar conectado": o Esc é para fechá-lo)
  // ou digitando (a tela de entrar com o número de telefone tem campo de texto).
  const PAGE_DIALOG_SEL = '[role="dialog"], [role="alertdialog"], [aria-modal="true"]';
  window.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || e.repeat || e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return;
    if (!backShown() || openDialog || document.querySelector(PAGE_DIALOG_SEL)) return;
    const el = document.activeElement;
    const typing = el && (el.isContentEditable || el.tagName === "TEXTAREA" || el.tagName === "SELECT"
      || (el.tagName === "INPUT" && !["checkbox", "radio", "button", "submit", "reset"].includes(el.type)));
    if (typing) return;
    e.preventDefault(); e.stopPropagation();
    goBack();
  }, true);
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
  // Vale para todas as contas: trocar de conta durante a apresentação não
  // pode mostrar nada sem desfoque.
  function togglePresenting() {
    presenting = !presenting;
    applyState();
    send("presenting", { on: presenting });
    toast(presenting ? "Modo apresentação ligado: tudo desfocado (Ctrl+Shift+P desliga)" : "Modo apresentação desligado");
  }

  // ------------------------------------------------- Sincronizar (menu ⋮)
  // O menu ⋮ da lista de conversas é do WhatsApp (React). Ao abri-lo, o item
  // "Sincronizar" entra como cópia visual de um item nativo, sem os ouvintes
  // dele. Se o WhatsApp mudar o menu, o item some, mas continua nas
  // configurações do WhatsApp Lite.
  let menuWatch = null;
  const MENU_LABEL = /^(menu|mais opções|more options)$/i;

  function isListMenuButton(btn) {
    if (btn.closest('#main, #pane-side, [data-wl-rail], .wl-backdrop, [data-testid="navbar-primary-section"], [data-testid="navbar-footer-section"]')) return false;
    // Na faixa da lista de conversas (o cabeçalho "WhatsApp" fica acima dela).
    const pane = document.querySelector("[data-wl-pane]");
    if (pane) {
      const p = pane.getBoundingClientRect();
      const r = btn.getBoundingClientRect();
      if (r.left < p.left - 1 || r.right > p.right + 1) return false;
    }
    const label = (btn.getAttribute("aria-label") || btn.getAttribute("title") || "").trim();
    const iconEl = btn.querySelector("[data-icon]");
    const iconName = (iconEl && iconEl.getAttribute("data-icon")) || "";
    return MENU_LABEL.test(label) || /^(menu|more|kebab)/i.test(iconName);
  }

  function watchMenu(e) {
    const btn = e.target instanceof Element && e.target.closest('button, [role="button"]');
    if (!btn || !isListMenuButton(btn)) return;
    const idle = !menuWatch;
    menuWatch = { button: btn, until: performance.now() + 2000 };
    // O menu abre com animação: confere a cada quadro até achá-lo no lugar.
    if (idle) requestAnimationFrame(function loop() { injectSyncItem(); if (menuWatch) requestAnimationFrame(loop); });
  }
  document.addEventListener("mousedown", watchMenu, true);
  document.addEventListener("click", watchMenu, true);
  document.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") watchMenu(e); }, true);

  /** Lista do menu que acabou de abrir junto ao botão ⋮. */
  function findMenu(button) {
    const b = button.getBoundingClientRect();
    for (const list of document.querySelectorAll('[role="application"] ul, ul[role="menu"], [role="menu"]')) {
      if (list.closest("[data-wl-rail], .wl-backdrop") || list.querySelectorAll("li, [role='menuitem']").length < 2) continue;
      const r = list.getBoundingClientRect();
      if (r.width < 1 || r.top < b.top - 8 || r.top > b.bottom + 80) continue;
      if (r.right < b.left - 360 || r.left > b.right + 360) continue;
      return list;
    }
    return null;
  }

  function injectSyncItem() {
    if (!menuWatch) return;
    if (performance.now() > menuWatch.until) { menuWatch = null; return; }
    const menu = findMenu(menuWatch.button);
    if (!menu) return;
    const button = menuWatch.button;
    menuWatch = null;
    if (menu.querySelector("[data-wl-sync]")) return;
    const items = menu.querySelectorAll("li, [role='menuitem']");
    const ref = items[items.length - 1];
    const item = cloneMenuItem(ref) || h("li", { class: "wl-menu-item", role: "button", tabindex: "-1" }, syncIcon(), "Sincronizar");
    item.setAttribute("data-wl-sync", "");
    const choose = (e) => {
      e.preventDefault(); e.stopPropagation();
      closeMenu(menu, button);
      openSyncDialog();
    };
    item.addEventListener("click", choose, true);
    item.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") choose(e); }, true);
    // Antes do último item (em geral "Desconectar").
    ref.before(item);
  }

  function syncIcon() {
    const svg = icon(ICONS.sync);
    svg.setAttribute("class", "wl-sync-icon");
    return svg;
  }

  /** Copia a aparência de um item nativo: classes e estrutura, sem os ouvintes. */
  function cloneMenuItem(ref) {
    if (!ref) return null;
    const item = ref.cloneNode(true);
    for (const el of [item, ...item.querySelectorAll("*")]) {
      for (const attr of ["id", "data-testid", "aria-label", "title", "aria-selected", "aria-checked", "data-icon"]) el.removeAttribute(attr);
    }
    const walker = document.createTreeWalker(item, NodeFilter.SHOW_TEXT);
    const texts = [];
    while (walker.nextNode()) if (walker.currentNode.nodeValue.trim()) texts.push(walker.currentNode);
    if (!texts.length) return null;
    texts[0].nodeValue = "Sincronizar";
    for (const t of texts.slice(1)) t.nodeValue = "";
    const native = item.querySelector("svg");
    if (native) {
      const svg = syncIcon();
      for (const attr of ["width", "height"]) if (native.getAttribute(attr)) svg.setAttribute(attr, native.getAttribute(attr));
      svg.setAttribute("class", ((native.getAttribute("class") || "") + " wl-sync-icon").trim());
      native.replaceWith(svg);
    }
    return item;
  }

  function closeMenu(menu, button) {
    const esc = { key: "Escape", code: "Escape", keyCode: 27, bubbles: true, cancelable: true };
    menu.dispatchEvent(new KeyboardEvent("keydown", esc));
    setTimeout(() => {
      if (menu.isConnected && button.isConnected) button.click();
    }, 60);
  }

  function openSyncDialog() {
    showDialog("Sincronizar conversas", [
      h("p", { class: "wl-text" }, "Recarrega o WhatsApp Web desta conta de forma limpa: ele reconecta ao celular e aos servidores do WhatsApp e recebe o que estiver faltando. Você continua conectado e nada é apagado das conversas."),
      h("p", { class: "wl-text" }, "Deixe o WhatsApp do celular aberto e com internet enquanto sincroniza. Conversas desatualizadas no próprio celular não mudam por aqui. Mensagens antigas de uma conversa: role até o início dela e peça ao celular."),
      h("div", { class: "wl-actions" },
        h("button", { type: "button", class: "wl-btn", onclick: closeDialog }, "Cancelar"),
        h("button", { type: "button", class: "wl-btn wl-primary", onclick: startSync }, "Sincronizar")),
    ]);
  }

  function busyToast(text) {
    toast(h("span", { style: "display:flex;align-items:center;gap:10px" }, h("span", { class: "wl-spin", "aria-hidden": "true" }), text), null, 0);
  }

  let syncTimer = 0;
  async function startSync() {
    closeDialog();
    busyToast("Sincronizando…");
    clearTimeout(syncTimer);
    syncTimer = setTimeout(() => toast("Não foi possível sincronizar agora. Tente de novo."), 15000);
    // Só o registro do service worker sai (a versão atual do WhatsApp Web se
    // instala de novo ao recarregar). Sessão, mensagens e caches da página
    // ficam onde estão.
    try {
      const sw = navigator.serviceWorker;
      const regs = sw ? await Promise.race([sw.getRegistrations(), new Promise((r) => setTimeout(() => r([]), 3000))]) : [];
      await Promise.race([Promise.all(regs.map((r) => r.unregister())), new Promise((r) => setTimeout(r, 3000))]);
    } catch (_) {}
    send("sync");
  }

  // Depois de recarregar: espera a lista de conversas aparecer e o WhatsApp
  // terminar a barra de "carregando conversas".
  function watchSyncDone() {
    busyToast("Sincronizando conversas…");
    const started = performance.now();
    let readySince = 0;
    const timer = setInterval(() => {
      const ready = document.getElementById("pane-side") && !document.querySelector("progress");
      readySince = ready ? readySince || performance.now() : 0;
      if (readySince && performance.now() - readySince > 1500) {
        clearInterval(timer);
        toast("Conversas sincronizadas.");
      } else if (performance.now() - started > 120000) {
        clearInterval(timer);
        toast("Recarregado. O WhatsApp ainda está trazendo conversas do celular; deixe-o conectado.", null, 8000);
      }
    }, 500);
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

  // Mensagens do host: preferências, contas, sincronização e atualizações.
  if (webview) {
    webview.addEventListener("message", (e) => {
      const d = e.data;
      if (!d || typeof d.wl !== "string") return;
      if (d.wl === "settings") return adoptSettings(d.data);
      if (d.wl === "presenting") {
        if (presenting !== !!d.on) { presenting = !!d.on; applyState(); }
        return;
      }
      if (d.wl === "accounts") { accounts = readAccounts(d); renderAccounts(); ensureBack(); return; }
      if (d.wl === "sync") {
        if (d.state === "reloaded") watchSyncDone();
        else if (d.state === "busy") { clearTimeout(syncTimer); toast("Termine a chamada antes de sincronizar."); }
        return;
      }
      if (d.wl === "update") onUpdate(d);
    });
  }

  // ----------------------------------------------------------- atualização
  // O host procura versão nova ao abrir e a cada 12 horas. Achando, a conta da
  // frente mostra o aviso uma vez; "Depois" fecha até a próxima procura. O
  // botão "Atualizar agora" das configurações só existe com versão nova.
  const upd = { state: "", version: "", notes: "", percent: null, error: false };
  let updatePopupLater = false;
  let updateBody = null;
  let updateRowEl = null;
  const UPDATE_FAILED = "Não foi possível baixar ou instalar a atualização. O app continua funcionando nesta versão; tente de novo mais tarde.";

  function onUpdate(d) {
    if (typeof d.version === "string" && d.version) upd.version = d.version;
    if (d.state === "none") {
      upd.state = "";
      toast("Você já está na versão mais recente (" + appVersion + ").");
    } else if (d.state === "checkError") {
      toast("Não foi possível procurar atualizações agora. Confira a internet e tente de novo.");
      return;
    } else if (d.state === "available") {
      upd.state = "available";
      upd.notes = typeof d.notes === "string" ? d.notes : "";
      if (d.popup) {
        if (openDialog) updatePopupLater = true;
        else openUpdateDialog();
      }
    } else if (d.state === "waitingCall" || d.state === "installing") {
      upd.state = d.state;
    } else if (d.state === "progress") {
      upd.state = "progress";
      const n = Number(d.percent);
      upd.percent = Number.isFinite(n) ? Math.max(0, Math.min(100, n)) : null;
    } else if (d.state === "installError") {
      upd.state = "failed";
      upd.error = true;
      if (!(updateBody && updateBody.isConnected)) toast(UPDATE_FAILED, null, 10000);
    } else return;
    refreshUpdateUi();
  }

  const updating = () => upd.state === "waitingCall" || upd.state === "progress" || upd.state === "installing";

  function startUpdate() {
    upd.error = false;
    upd.state = "progress";
    upd.percent = null;
    send("installUpdate");
    if (!(updateBody && updateBody.isConnected)) openUpdateDialog();
    else refreshUpdateUi();
  }

  function showPendingUpdatePopup() {
    if (updatePopupLater && !openDialog && upd.state === "available") {
      updatePopupLater = false;
      openUpdateDialog();
    }
  }

  function openUpdateDialog() {
    updatePopupLater = false;
    updateBody = h("div", { "aria-live": "polite" });
    showDialog("Nova atualização disponível", [updateBody]);
    renderUpdateBody();
  }

  function bar(percent) {
    const fill = h("span", {});
    if (percent != null) fill.style.width = percent + "%";
    return h("div", { class: "wl-bar" + (percent == null ? " wl-indet" : ""), role: "progressbar", "aria-valuemin": "0", "aria-valuemax": "100",
      ...(percent == null ? {} : { "aria-valuenow": String(percent) }) }, fill);
  }

  function renderUpdateBody() {
    if (!(updateBody && updateBody.isConnected)) return;
    const v = upd.version;
    const parts = [];
    if (upd.state === "waitingCall") {
      parts.push(h("p", { class: "wl-text" }, "Há uma chamada em andamento. A atualização para a versão " + v + " começa assim que ela terminar."), bar(null));
    } else if (upd.state === "progress") {
      parts.push(h("p", { class: "wl-text" }, "Baixando a versão " + v + "…" + (upd.percent != null ? " " + upd.percent + "%" : "")), bar(upd.percent));
    } else if (upd.state === "installing") {
      parts.push(h("p", { class: "wl-text" }, "Instalando a versão " + v + ". O WhatsApp Lite vai fechar e abrir de novo sozinho."), bar(100));
    } else if (upd.state === "available") {
      parts.push(h("p", { class: "wl-text" }, "A versão " + v + " do WhatsApp Lite está pronta para instalar. Você está na versão " + appVersion + "."));
      if (upd.notes) parts.push(h("p", { class: "wl-notes" }, upd.notes));
      if (upd.error) parts.push(h("p", { class: "wl-error", role: "alert" }, UPDATE_FAILED));
      parts.push(h("p", { class: "wl-text" }, "O app baixa e instala a versão nova e reinicia sozinho. Contas, conversas e preferências continuam como estão."),
        h("div", { class: "wl-actions" },
          h("button", { type: "button", class: "wl-btn", onclick: closeDialog }, "Depois"),
          h("button", { type: "button", class: "wl-btn wl-primary", onclick: startUpdate }, "Atualizar agora")));
    } else {
      parts.push(h("p", { class: "wl-error", role: "alert" }, UPDATE_FAILED),
        h("div", { class: "wl-actions" }, h("button", { type: "button", class: "wl-btn", onclick: closeDialog }, "Fechar")));
    }
    updateBody.replaceChildren(...parts);
  }

  /** Linha "Atualizações" das configurações. */
  function updateRow() {
    if (upd.state === "available") {
      return h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Nova versão " + upd.version + " disponível", h("small", {}, "Você está na versão " + appVersion + ". O app reinicia sozinho depois de instalar.")),
        h("button", { type: "button", class: "wl-btn wl-primary", onclick: () => { closeDialog(); startUpdate(); } }, "Atualizar agora"));
    }
    if (updating()) {
      const detail = upd.state === "waitingCall" ? "Começa quando a chamada terminar."
        : upd.state === "installing" ? "Instalando; o app vai reiniciar."
        : "Baixando" + (upd.percent != null ? ": " + upd.percent + "%" : "…");
      return h("div", { class: "wl-row" }, h("span", { class: "wl-label" }, "Atualizando para a versão " + upd.version, h("small", {}, detail)));
    }
    return h("div", { class: "wl-row" },
      h("span", { class: "wl-label" }, "Você está na versão " + appVersion, h("small", {}, "O app procura versão nova ao abrir e a cada 12 horas.")),
      h("button", { type: "button", class: "wl-btn", onclick: () => { send("checkUpdate"); toast("Procurando atualizações…"); } }, "Procurar atualizações"));
  }

  function refreshUpdateUi() {
    renderUpdateBody();
    if (updateRowEl && updateRowEl.isConnected) {
      const next = updateRow();
      updateRowEl.replaceWith(next);
      updateRowEl = next;
    }
    // Aviso fechado durante o download: o progresso segue num aviso embaixo.
    if (updating() && !(updateBody && updateBody.isConnected) && !(updateRowEl && updateRowEl.isConnected)) {
      const text = upd.state === "waitingCall" ? "Atualização: esperando a chamada terminar."
        : upd.state === "installing" ? "Instalando a atualização… o app vai reiniciar."
        : "Baixando a atualização" + (upd.percent != null ? ": " + upd.percent + "%" : "…");
      busyToast(text);
    }
  }

  // Um observador só, agrupado por quadro: repõe os botões e a marca do painel
  // quando o WhatsApp redesenha essas partes.
  let scheduled = false;
  function tick() {
    scheduled = false;
    ensureRail();
    ensureAccounts();
    ensureBack();
    injectSyncItem();
    markPane();
    syncRail();
    ensureResizer();
    if (!dragging) placeResizer();
  }
  function start() {
    applyState();
    tick();
    // Pede o estado atual: depois de recarregar, o embutido no script pode
    // estar velho (preferências mudadas, outras contas).
    send("ready");
    new MutationObserver(() => {
      if (!linkedSent) checkLinked();
      if (!scheduled) { scheduled = true; requestAnimationFrame(tick); }
    }).observe(document.body, { childList: true, subtree: true });
  }

  applyState();
  if (document.body) start();
  else document.addEventListener("DOMContentLoaded", start, { once: true });
})
