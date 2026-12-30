// Interface própria do WhatsApp Lite dentro da página: largura ajustável da
// lista de conversas, desfoque de privacidade, editor de cores do tema, fotos
// das outras contas na barra de ícones, o "Sincronizar" do menu ⋮, o
// "Voltar" na tela do QR code, o item do WhatsApp Lite (versão e
// atualização) nas Configurações do WhatsApp, as perguntas do host em pop-up
// (remover conta, conta repetida, onde salvar um download) e o progresso dos
// downloads.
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
    const dl = s.downloads || {};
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
      // A página só muda o "perguntar". Pasta e ação lembrada são do host; da
      // pasta chegam só o nome e o caminho abreviado (settings.rs).
      downloads: {
        ask: bool(dl.ask, true),
        action: ["save", "saveAs", "open"].includes(dl.action) ? dl.action : "save",
        custom: bool(dl.custom, false),
        folderName: typeof dl.folderName === "string" && dl.folderName ? dl.folderName : "Downloads",
        folderPath: typeof dl.folderPath === "string" ? dl.folderPath : "",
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
    refreshDownloadsSettings();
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
    .wl-btn.wl-primary { background: var(--WDS-accent, #21c063); color: var(--wl-on-accent, #0a0a0a); font-weight: 600; }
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
      background: var(--WDS-accent, #21c063); color: var(--wl-on-accent, #0a0a0a); font: 600 10px/16px "Segoe UI", system-ui, sans-serif; text-align: center;
      box-shadow: 0 0 0 2px var(--WDS-components-surface-nav-bar, #1d1f1f); }
    html[data-wl-blur~="photos"] .wl-acct img { ${BLUR_RULE} }
    html[data-wl-hover] .wl-acct:hover img { filter: none !important; }

    /* Sincronizar: ícone do item no menu ⋮ e indicador de progresso. */
    .wl-sync-icon { fill: none !important; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
    .wl-menu-item { display: flex; align-items: center; gap: 14px; padding: 0 20px; height: 40px; cursor: pointer; list-style: none;
      color: var(--WDS-content-default, #fafafa); font: 14.5px/1 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; }
    .wl-menu-item:hover { background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); }
    .wl-menu-item svg { width: 20px; height: 20px; }
    .wl-menu-label { margin-left: 14px; color: var(--WDS-content-default, #fafafa); font: 14.5px/1 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; white-space: nowrap; }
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
    /* Item do WhatsApp Lite nas Configurações do WhatsApp: cópia visual de um
       item nativo; estas regras só completam a cópia (ou desenham o item
       inteiro quando a cópia não serve). */
    [data-wl-settings] { cursor: pointer; }
    [data-wl-settings]:focus-visible { outline: 2px solid var(--WDS-accent, #21c063); outline-offset: -2px; }
    [data-wl-settings] .wl-set-icon { fill: none !important; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
    [data-wl-settings].wl-set-new .wl-set-icon { color: var(--WDS-accent, #21c063); }
    .wl-set-item { all: unset; box-sizing: border-box; display: flex; align-items: center; width: 100%; min-height: 64px; cursor: pointer;
      font: 14px/1.35 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; color: var(--WDS-content-default, #fafafa); }
    .wl-set-item:hover { background: var(--WDS-surface-highlight, rgba(255,255,255,.06)); }
    .wl-set-item .wl-set-icon { width: 24px; height: 24px; flex: none; margin: 0 20px 0 24px; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-set-text { display: flex; flex-direction: column; min-width: 0; padding: 12px 24px 12px 0; }
    .wl-set-title { font-size: 16px; }
    .wl-set-sub { font-size: 13.5px; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-ok { display: inline-flex; align-items: center; gap: 6px; font-size: 13px; color: var(--WDS-accent, #21c063); white-space: nowrap; }
    .wl-btn.wl-ok { color: var(--WDS-accent, #21c063); }
    .wl-ok svg { width: 16px; height: 16px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
    .wl-bar > span { display: block; height: 100%; border-radius: 3px; background: var(--WDS-accent, #21c063); transition: width .2s ease; }
    .wl-bar.wl-indet > span { width: 30%; animation: wl-indet 1.2s ease-in-out infinite; }
    @keyframes wl-indet { from { transform: translateX(-100%) } to { transform: translateX(340%) } }
    .wl-spin { width: 14px; height: 14px; flex: none; border-radius: 50%; border: 2px solid currentColor; border-right-color: transparent; animation: wl-rot .8s linear infinite; }
    @keyframes wl-rot { to { transform: rotate(360deg) } }
    /* Perguntas do host: camada própria acima dos outros modais. */
    .wl-backdrop.wl-ask { z-index: 2147483002; }
    .wl-ask .wl-dialog { width: min(420px, calc(100vw - 32px)); }
    .wl-ask .wl-head { gap: 12px; justify-content: flex-start; }
    .wl-ask .wl-head h2 { flex: 1; min-width: 0; line-height: 1.3; }
    .wl-ask-icon { width: 36px; height: 36px; flex: none; border-radius: 50%; display: grid; place-items: center;
      background: color-mix(in srgb, var(--WDS-accent, #21c063) 18%, transparent); color: var(--WDS-accent, #21c063); }
    .wl-ask-icon.wl-warn { background: color-mix(in srgb, var(--WDS-content-critical, #fb5061) 16%, transparent); color: var(--WDS-content-critical, #fb5061); }
    .wl-ask-icon svg, .wl-file svg, .wl-ask-stack svg, .wl-dl svg:not(.wl-x svg) { width: 20px; height: 20px; flex: none; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
    .wl-file { display: flex; align-items: center; gap: 10px; margin: 0 0 12px; padding: 10px 12px; border-radius: 12px;
      background: var(--WDS-surface-highlight, rgba(255,255,255,.06)); }
    .wl-file svg { color: var(--WDS-content-deemphasized, #aaa); }
    .wl-file-name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 600; }
    .wl-file-size { flex: none; font-size: 12px; color: var(--WDS-content-deemphasized, #aaa); font-variant-numeric: tabular-nums; }
    .wl-ask-stack { display: flex; flex-direction: column; gap: 8px; margin-top: 4px; }
    .wl-ask-stack .wl-btn { display: flex; align-items: center; gap: 12px; width: 100%; padding: 10px 14px; border-radius: 12px; font-size: 14px; font-weight: 600; }
    .wl-ask-stack .wl-btn > span { display: flex; flex-direction: column; min-width: 0; }
    .wl-ask-stack .wl-btn small { font-size: 12px; font-weight: 400; opacity: .78; }
    .wl-btn.wl-danger { background: var(--WDS-content-critical, #fb5061); color: #fff; font-weight: 600; }
    .wl-btn.wl-danger:hover { background: var(--WDS-content-critical, #fb5061); filter: brightness(1.1); }
    .wl-checkrow { display: flex; align-items: center; gap: 8px; margin: 14px 0 0; font-size: 13px; color: var(--WDS-content-deemphasized, #aaa); cursor: pointer; width: fit-content; }
    .wl-check { margin: 0; width: 16px; height: 16px; accent-color: var(--WDS-accent, #21c063); cursor: pointer; }
    .wl-check:focus-visible { outline: 2px solid var(--WDS-accent, #21c063); outline-offset: 2px; }
    /* No pop-up o foco aparece sempre (também depois do mouse): mostra o que o Enter faz. */
    .wl-ask .wl-btn:focus, .wl-ask .wl-x:focus { outline: 2px solid var(--WDS-content-default, #e9edef); outline-offset: 2px; }
    .wl-ask .wl-btn.wl-primary:focus { outline-color: var(--WDS-accent, #21c063); }
    .wl-ask .wl-btn:disabled { opacity: .45; cursor: default; }
    .wl-ask .wl-btn:disabled:hover { background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); }
    .wl-toast .wl-toast-action { color: var(--WDS-accent, #21c063); font-weight: 600; background: transparent; }
    .wl-toast .wl-toast-action:hover { background: var(--WDS-surface-highlight, rgba(255,255,255,.1)); }
    /* Downloads: um cartão por arquivo no canto inferior direito. */
    .wl-dl { position: fixed; z-index: 2147482999; right: 16px; bottom: 16px; display: flex; flex-direction: column; gap: 8px; width: min(340px, calc(100vw - 32px));
      font: 13px/1.4 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; }
    .wl-dl:empty { display: none; }
    .wl-dl-card { padding: 10px 10px 10px 12px; border-radius: 12px; background: var(--WDS-surface-elevated-default, #1d1f1f); color: var(--WDS-content-default, #fafafa);
      box-shadow: 0 10px 30px rgba(0,0,0,.35); animation: wl-fade .15s ease; }
    .wl-dl-row { display: flex; align-items: center; gap: 10px; min-height: 26px; }
    .wl-dl-ico { display: grid; place-items: center; width: 18px; flex: none; color: var(--WDS-accent, #21c063); }
    .wl-dl-ico svg { width: 18px !important; height: 18px !important; }
    .wl-dl-card.wl-failed .wl-dl-ico { color: var(--WDS-content-critical, #fb5061); }
    .wl-dl-title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .wl-dl-pct { flex: none; font-variant-numeric: tabular-nums; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-dl-sub { margin: 0 0 0 28px; font-size: 12px; color: var(--WDS-content-deemphasized, #aaa); }
    .wl-dl .wl-bar { margin: 6px 4px 2px 28px; }
    .wl-dl-actions { display: flex; flex-wrap: wrap; gap: 8px; margin: 8px 0 0 28px; }
    .wl-dl .wl-x { width: 26px; height: 26px; flex: none; }
    .wl-dl .wl-x svg { width: 14px; height: 14px; }
    .wl-path { overflow-wrap: anywhere; }
    @media (prefers-reduced-motion: reduce) { .wl-backdrop, .wl-switch, .wl-switch::after, .wl-rail-btn, .wl-back, .wl-dl-card { animation: none; transition: none; } .wl-spin { animation-duration: 2.4s; } }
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

  /** "#rrggbb" -> [r, g, b]. */
  const channels = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  /** "#rrggbb" -> "r, g, b". */
  const rgbOf = (hex) => channels(hex).join(", ");
  /** Mistura em sRGB (o mesmo que color-mix(in srgb, a p%, b)), em #rrggbb. */
  const mixHex = (a, p, b) => {
    const x = channels(a), y = channels(b);
    return "#" + x.map((v, i) => Math.round(v * p + y[i] * (1 - p)).toString(16).padStart(2, "0")).join("");
  };

  /** Luminância relativa (WCAG) de #rrggbb. */
  const luminance = (hex) => {
    const [r, g, b] = channels(hex).map((v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  /** Preto ou branco, o de maior contraste sobre a cor. */
  const onColor = (hex) => {
    const l = luminance(hex);
    return (l + 0.05) / 0.05 >= 1.05 / (l + 0.05) ? "#0a0a0a" : "#ffffff";
  };

  function themeCss() {
    if (!state.theme.enabled) return "";
    const decl = [];
    for (const slot of SLOTS) {
      const c = state.theme.colors[slot.id];
      if (!c || !HEX.test(c)) continue;
      // O WhatsApp também usa as cores como "r, g, b" em rgba(var(--X-RGB), a)
      // (WDS) ou rgba(var(--x-rgb), a) (variáveis antigas): sem o par, essas
      // partes ficam com a cor do tema original. A mais visível é o brilho
      // sobre o logo na tela de carregamento, que virava dois blocos cinza.
      const put = (v, hex) => decl.push(`${v}: ${hex} !important; ${v}-RGB: ${rgbOf(hex)} !important; ${v}-rgb: ${rgbOf(hex)} !important;`);
      for (const v of slot.vars) put(v, c);
      if (slot.id === "accent") {
        // Texto sobre o destaque (botão principal): preto ou branco, o que
        // tiver mais contraste com a cor escolhida.
        decl.push(`--wl-on-accent: ${onColor(c)} !important;`);
        put("--WDS-accent-deemphasized", mixHex(c, 0.28, "#000000"));
        put("--WDS-components-filter-surface-selected", mixHex(c, 0.28, "#000000"));
        put("--WDS-accent-emphasized", mixHex(c, 0.35, "#ffffff"));
      }
    }
    // Logo da tela de carregamento: o WhatsApp o pinta com 10% de preto (tema
    // claro) ou 20% de branco (escuro); sobre um fundo do tema, segue o texto.
    const text = state.theme.colors.text;
    if (text && HEX.test(text)) decl.push(`--startup-icon: color-mix(in srgb, ${text} 20%, transparent) !important;`);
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
    // Seta para baixo numa bandeja: baixar a versão nova.
    download: ["M12 3.5v11", "M7.5 10.5l4.5 4.5 4.5-4.5", "M4.5 19.5h15"],
    // Visto dentro do círculo: atualizado.
    check: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z", "M8.2 12.3l2.6 2.6 5-5.2"],
    // Triângulo de atenção: perguntas com risco (remover conta).
    warn: ["M10.3 4.2a2 2 0 0 1 3.4 0l7.4 12.8a2 2 0 0 1-1.7 3H4.6a2 2 0 0 1-1.7-3z", "M12 9.5v4.2", "M12 16.8h.01"],
    info: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z", "M12 11v5.5", "M12 7.6h.01"],
    folder: ["M3.5 7A1.5 1.5 0 0 1 5 5.5h4.2l2 2.2H19A1.5 1.5 0 0 1 20.5 9.2v8.3A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z"],
    // Caixa com seta saindo: abrir com o programa padrão.
    open: ["M14 4h6v6", "M20 4l-8.5 8.5", "M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10"],
    file: ["M14 3.5H7A1.5 1.5 0 0 0 5.5 5v14A1.5 1.5 0 0 0 7 20.5h10a1.5 1.5 0 0 0 1.5-1.5V8z", "M14 3.5V8h4.5"],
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
  let accounts = { self: "", list: [], back: "", trash: [] };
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
        // Já apareceu logada neste computador (a marca fica mesmo no QR code).
        linked: a.linked === true,
        // Página dela no QR code agora (o host já manda sem foto).
        offline: a.offline === true,
        // O mesmo WhatsApp desta janela (o número vinculado duas vezes).
        same: a.same === true,
      })),
      // Conta para onde o "Voltar" do QR code leva; vazio = sem botão.
      back: typeof d.back === "string" ? d.back : "",
      // Lixeira: contas removidas que ainda podem voltar (a mais recente
      // primeiro). Todas: a lixeira não tem teto, e uma conta removida antes
      // não pode sumir da lista por causa das mais novas.
      trash: (Array.isArray(d.trash) ? d.trash : []).filter((r) => r && typeof r.id === "string" && ACCOUNT_ID.test(r.id)).map((r) => ({
        id: r.id,
        photo: typeof r.photo === "string" && r.photo.startsWith("https://") ? r.photo : "",
        removedAt: Number(r.removedAt) || 0,
        until: Number(r.until) || 0,
      })),
    };
  }

  const ACCOUNT_ID = /^[0-9a-f]{32}$/;
  const shortDate = (ms) => { try { return new Date(ms).toLocaleDateString("pt-BR", { day: "2-digit", month: "2-digit" }); } catch (_) { return ""; } };

  // Conta removida: o host a pôs na lixeira (a sessão fica guardada) e este
  // aviso traz "Desfazer". Depois de sumir, "Restaurar" nas Configurações.
  // Conta que nunca foi conectada sai de vez (undo: false): aviso sem botão.
  function onAccountRemoved(d) {
    if (typeof d.id !== "string" || !ACCOUNT_ID.test(d.id)) return;
    const n = Number(d.n) || 0;
    if (d.undo === false) return toast((n ? "Conta " + n : "Conta") + " removida deste computador.");
    const undo = h("button", { type: "button", class: "wl-btn wl-toast-action", onclick: () => { undo.disabled = true; send("restoreAccount", { id: d.id }); } }, "Desfazer");
    toast(h("span", {}, (n ? "Conta " + n : "Conta") + " removida deste computador."), undo, 12000);
  }
  function onAccountRestored(d) {
    const n = Number(d.n) || 0;
    toast((n ? "Conta " + n : "Conta") + " de volta, com a sessão de antes.");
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
      renderAccounts();
    }
    if (!profile || document.querySelector('[data-wl-rail="accounts"]')) return;
    const add = h("button", { type: "button", class: "wl-rail-btn wl-add-wa", title: "Adicionar outra conta do WhatsApp", "aria-label": "Adicionar outra conta do WhatsApp",
      onclick: () => send("addAccount") }, addAccountIcon());
    profile.before(h("div", { class: "wl-accounts", "data-wl-rail": "accounts" }, h("div", { class: "wl-rail-item" }, add), h("div", { class: "wl-acct-list" })));
    renderAccounts();
  }

  /** Caminho da foto (o arquivo); a query do CDN muda a cada sessão. */
  function photoPath(url) {
    try { return url ? new URL(url).pathname : ""; } catch (_) { return ""; }
  }

  // A barra mostra as OUTRAS contas. Uma conta que é o mesmo WhatsApp desta
  // janela (`same`, decidido pelo host com as fotos das duas páginas logadas)
  // não aparece; e nenhuma conta aparece com a foto desta, nem antes de o host
  // responder: no lugar vai o número dela.
  function renderAccounts() {
    const box = document.querySelector('[data-wl-rail="accounts"] .wl-acct-list');
    if (!box) return;
    const mine = photoPath(photoSent);
    box.replaceChildren(...accounts.list.filter((a) => a.id !== accounts.self && !a.same).map((a) => {
      const label = "Conta " + a.n + (a.offline ? " (desconectada)" : "") + (a.unread ? ": " + unreadText(a.unread) : "");
      const number = h("span", { class: "wl-acct-n", "aria-hidden": "true" }, String(a.n));
      const photo = a.photo && !(mine && photoPath(a.photo) === mine) ? a.photo : "";
      const pic = photo ? h("img", { src: photo, alt: "", draggable: "false", referrerpolicy: "no-referrer", onerror: () => pic.replaceWith(number) }) : number;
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
      a.same ? h("p", { class: "wl-text" }, "Esta conta é o mesmo WhatsApp da conta aberta aqui: o mesmo número foi conectado duas vezes neste computador.") : null,
      h("p", { class: "wl-text" }, main
        ? "Conta principal. Para sair dela, use ⋮ > Desconectar dentro da própria conta."
        : "Remover tira esta conta deste computador; as outras não mudam. Por 7 dias dá para desfazer (a sessão fica guardada); depois, ela é apagada. Para o celular também esquecer este computador, antes use ⋮ > Desconectar dentro da conta."),
      h("div", { class: "wl-actions" },
        main ? null : h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("removeAccount", { id: a.id }); } }, "Remover deste computador"),
        isSelf ? null : h("button", { type: "button", class: "wl-btn wl-primary", onclick: () => { closeDialog(); send("switchAccount", { id: a.id }); } }, "Abrir")),
    ]);
  }

  // --------------------------------------- "Voltar" na tela do QR code
  // Qualquer conta parada no QR code (acabou de ser adicionada, foi
  // desconectada pelo celular, ou é a principal deslogada com outra conta
  // vinculada). O host diz para qual conta o botão leva (`back`; vazio = sem
  // botão, como na principal sozinha) e decide o resto: a conta que nunca foi
  // vinculada sai e tem a sessão apagada; as outras só ficam para trás, ainda
  // na barra.
  const QR_SEL = '[data-testid="link-device-qr-code"]';
  // Conta logada: barra de ícones ou lista de conversas na tela.
  const LINKED_SEL = '[data-testid="navbar-footer-section"], [data-testid="navbar-primary-section"], #side, #pane-side';
  // Estado de login avisado ao host: "linked", "qr" ou "" (carregando, nada avisado).
  let login = "";
  let loginTimer = 0;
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

  // Confere se a conta está logada ou no QR code e avisa o host quando muda:
  // logada deixa de ser "conta nova"; no QR code, a foto gravada dela sai da
  // barra das outras contas. Duas consultas por id/testid; roda no tick (no
  // máximo uma vez por quadro) e, pelo observador, no máximo a cada 250 ms
  // (checkLoginSoon): com a janela escondida o requestAnimationFrame para.
  function checkLogin() {
    const now = document.querySelector(LINKED_SEL) ? "linked" : document.querySelector(QR_SEL) ? "qr" : "";
    if (now && now !== login) {
      login = now;
      send(now === "linked" ? "accountLinked" : "accountUnlinked");
    }
    return now;
  }
  function checkLoginSoon() {
    if (!loginTimer) loginTimer = setTimeout(() => { loginTimer = 0; checkLogin(); }, 250);
  }

  function ensureBack() {
    const now = checkLogin();
    const target = accounts.back ? accounts.list.find((a) => a.id === accounts.back) : null;
    // Quem tem "Voltar" é o host que decide, inclusive a principal.
    const show = !!target && target.id !== accounts.self && now === "qr";
    if (!show) {
      if (backBtn) backBtn.remove();
      return;
    }
    const me = accounts.list.find((a) => a.id === accounts.self);
    const label = me && me.fresh
      ? "Voltar para a Conta " + target.n + " sem adicionar esta conta"
      : "Voltar para a Conta " + target.n + " (esta conta continua na barra e pode ser conectada depois)";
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
    // O painel de Ligações abre sobre a lista e também tem um id="side", que vem
    // antes no documento: marcá-lo encolhia a camada e soltava a lista de trás.
    const side = [...document.querySelectorAll('[id="side"]')].find((el) => !el.closest('[data-testid="drawer-left"]'));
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
    if (!r || r.width < 1 || openDialog || askOpen) { resizer.style.display = "none"; return; }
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
    // Uma pergunta do host aberta fica com o foco (está por cima).
    if (askOpen) askOpen.focusTarget.focus();
    else close.focus();
  }

  // ------------------------------------------------ perguntas do host
  // Quem pergunta é o host, não a página: remover uma conta, conta repetida,
  // aviso de falha, onde salvar um download. A pergunta chega com um id
  // gerado pelo host e aparece numa camada própria, acima dos outros modais
  // (abrir as Configurações não engole uma pergunta sem resposta), uma por
  // vez. A página só devolve a escolha para esse id; o host confere e age.
  // Esc e o X valem a escolha segura; clicar fora não fecha.
  // O teclado é tratado na janela e no documento, na fase de captura, com
  // listeners registrados na criação do documento (antes de qualquer script
  // do WhatsApp), enquanto há pergunta aberta: Esc, Enter e Tab valem mesmo
  // com o foco fora do pop-up (clique no texto ou no fundo), e nenhuma tecla
  // chega ao WhatsApp por trás (Esc fecharia o visualizador de mídia ou a
  // conversa embaixo), nem o keyup nem a repetição de uma tecla que foi
  // apertada com o pop-up aberto. Ctrl+Shift+L (bloquear) passa.
  // "Não perguntar de novo" só vale para os botões que o host marca como
  // lembráveis (as formas de salvar): marcada a caixa, "Abrir" fica
  // desativado, porque abrir é sempre uma escolha de cada vez.
  const ASK_ID = /^[0-9a-f]{16,64}$/;
  const DANGER_GUARD_MS = 600;
  const ASK_ICONS = { save: ICONS.download, saveAs: ICONS.folder, open: ICONS.open };
  const askQueue = [];
  let askOpen = null;

  function readAsk(d) {
    if (typeof d.id !== "string" || !ASK_ID.test(d.id) || typeof d.title !== "string" || typeof d.safe !== "string" || !d.safe || !Array.isArray(d.buttons)) return null;
    const buttons = d.buttons.filter((b) => b && typeof b.id === "string" && typeof b.label === "string").slice(0, 4)
      .map((b) => ({ id: b.id, label: b.label, style: b.style === "primary" || b.style === "danger" ? b.style : "", hint: typeof b.hint === "string" ? b.hint : "", remember: b.remember === true }));
    const file = d.file && typeof d.file.name === "string" ? { name: d.file.name, size: typeof d.file.size === "string" ? d.file.size : "" } : null;
    return {
      id: d.id, title: d.title, buttons, safe: d.safe, file,
      kind: d.kind === "download" || d.kind === "warning" ? d.kind : "info",
      text: typeof d.text === "string" ? d.text : "",
      focus: typeof d.focus === "string" ? d.focus : d.safe,
      check: typeof d.check === "string" ? d.check : "",
    };
  }

  function onAsk(raw) {
    const q = readAsk(raw);
    if (!q) return;
    // Repetida (o host reenviou): só confirma de novo.
    if (askOpen && askOpen.q.id === q.id) return send("askShown", { id: q.id });
    if (askQueue.some((x) => x.id === q.id)) return;
    if (askOpen) askQueue.push(q);
    else showAsk(q);
  }

  function onAskClose(id) {
    if (askOpen && askOpen.q.id === id) closeAsk();
    else {
      const i = askQueue.findIndex((x) => x.id === id);
      if (i >= 0) askQueue.splice(i, 1);
    }
  }

  function showAsk(q) {
    const shownAt = performance.now();
    const check = q.check ? h("input", { type: "checkbox", class: "wl-check" }) : null;
    const lembra = (choice) => q.buttons.some((b) => b.id === choice && b.remember);
    const answer = (choice) => {
      if (!askOpen || askOpen.q !== q) return;
      send("answer", { id: q.id, choice, remember: !!(check && check.checked) && lembra(choice) });
      closeAsk();
    };
    const stack = q.buttons.some((b) => b.hint);
    const buttons = q.buttons.map((b) => h("button", {
      type: "button", class: "wl-btn" + (b.style ? " wl-" + b.style : ""), "data-choice": b.id,
      onclick: () => {
        // Clique duplo que cai no botão de perigo assim que o aviso abre não vale.
        if (b.style === "danger" && performance.now() - shownAt < DANGER_GUARD_MS) return;
        answer(b.id);
      },
    }, stack && ASK_ICONS[b.id] ? icon(ASK_ICONS[b.id]) : null,
      stack ? h("span", {}, b.label, b.hint ? h("small", {}, b.hint) : null) : b.label));
    const kindIcon = q.kind === "download" ? ICONS.download : q.kind === "warning" ? ICONS.warn : ICONS.info;
    const close = h("button", { type: "button", class: "wl-x", "aria-label": q.kind === "download" ? "Cancelar o download" : "Fechar", onclick: () => answer(q.safe) }, icon(ICONS.close));
    const heading = h("h2", { id: "wl-ask-title" }, q.title);
    const dialog = h("div", { class: "wl-dialog", role: q.kind === "warning" ? "alertdialog" : "dialog", "aria-modal": "true", "aria-labelledby": "wl-ask-title", "data-wl-ask": q.kind },
      h("div", { class: "wl-head" }, h("span", { class: "wl-ask-icon" + (q.kind === "warning" ? " wl-warn" : ""), "aria-hidden": "true" }, icon(kindIcon)), heading, close),
      q.file ? h("div", { class: "wl-file" }, icon(ICONS.file), h("span", { class: "wl-file-name", title: q.file.name }, q.file.name), q.file.size ? h("span", { class: "wl-file-size" }, q.file.size) : null) : null,
      ...q.text.split(/\n\s*\n/).map((t) => t.trim()).filter(Boolean).map((t) => h("p", { class: "wl-text" }, t)),
      h("div", { class: stack ? "wl-ask-stack" : "wl-actions" }, ...buttons),
      check ? h("label", { class: "wl-checkrow" }, check, h("span", {}, q.check)) : null);
    // Clique no texto, no nome do arquivo ou no fundo não tira o foco do
    // botão (o Enter continua valendo o que está marcado).
    const backdrop = h("div", { class: "wl-backdrop wl-ask", onmousedown: (e) => { if (!e.target.closest("button, input, label")) e.preventDefault(); } }, dialog);
    if (check) {
      // Marcada a caixa, só os botões lembráveis ficam ativos.
      const sync = () => buttons.forEach((b) => {
        const off = check.checked && !lembra(b.dataset.choice);
        b.disabled = off;
        b.title = off ? "Abrir vale só desta vez: não fica lembrado." : "";
      });
      check.addEventListener("change", sync);
    }
    const focusTarget = buttons.find((b) => b.dataset.choice === q.focus) || buttons.find((b) => b.dataset.choice === q.safe) || buttons[0] || close;
    document.body.appendChild(backdrop);
    askOpen = { q, backdrop, dialog, check, focusTarget, answer, returnFocus: openDialog ? null : document.activeElement };
    placeResizer();
    focusTarget.focus();
    send("askShown", { id: q.id });
  }

  // Teclas apertadas com o pop-up aberto: a repetição e o keyup delas
  // também não passam (quando chegam, o pop-up já pode ter fechado).
  const askKeysDown = new Set();
  const askSeen = new WeakSet();
  const keyOf = (e) => e.code || e.key;
  function swallow(e) {
    askSeen.add(e);
    e.stopImmediatePropagation();
    e.stopPropagation();
  }
  function onAskKey(e) {
    if (askSeen.has(e)) return;
    if (!askOpen) {
      // Repetição de uma tecla segurada desde o pop-up: não passa. Tecla
      // apertada de novo (keyup perdido) volta a ser do WhatsApp.
      if (askKeysDown.has(keyOf(e)) && e.repeat) { e.preventDefault(); swallow(e); }
      else askKeysDown.delete(keyOf(e));
      return;
    }
    // Bloquear agora continua valendo (o host fecha a pergunta).
    if (e.ctrlKey && e.shiftKey && e.code === "KeyL") return;
    askKeysDown.add(keyOf(e));
    const { q, dialog, check, focusTarget, answer } = askOpen;
    const inside = dialog.contains(document.activeElement);
    if (e.repeat && (e.key === "Escape" || e.key === "Enter")) e.preventDefault();
    else if (e.key === "Escape") { e.preventDefault(); answer(q.safe); }
    else if (e.key === "Enter" && (!inside || document.activeElement === check)) {
      // Foco fora do pop-up ou na caixa de marcar: vale o botão do foco inicial.
      e.preventDefault();
      focusTarget.click();
    } else if (e.key === "Tab") {
      // O foco não sai do pop-up.
      const all = [...dialog.querySelectorAll("button:not([disabled]), input")];
      const i = inside ? all.indexOf(document.activeElement) : -1;
      const next = e.shiftKey ? (i <= 0 ? all.length - 1 : i - 1) : (i + 1) % all.length;
      e.preventDefault();
      all[next].focus();
    } else if (!inside && (e.key === " " || e.key === "Spacebar")) e.preventDefault();
    swallow(e);
  }
  function onAskKeyRest(e) {
    if (askSeen.has(e)) return;
    const k = keyOf(e);
    if (!askOpen && !askKeysDown.has(k)) return;
    if (e.type === "keyup") askKeysDown.delete(k);
    if (e.ctrlKey && e.shiftKey && e.code === "KeyL") return;
    swallow(e);
  }
  for (const target of [window, document]) {
    target.addEventListener("keydown", onAskKey, true);
    target.addEventListener("keypress", onAskKeyRest, true);
    target.addEventListener("keyup", onAskKeyRest, true);
  }

  function closeAsk() {
    if (!askOpen) return;
    const { backdrop, returnFocus } = askOpen;
    backdrop.remove();
    askOpen = null;
    placeResizer();
    if (askQueue.length) return showAsk(askQueue.shift());
    setTimeout(showPendingUpdatePopup, 300);
    if (openDialog) {
      const x = openDialog.backdrop.querySelector(".wl-x");
      if (x) x.focus();
    } else if (returnFocus && returnFocus.isConnected) returnFocus.focus();
  }

  // ------------------------------------------------------------ downloads
  // Um cartão por download no canto inferior direito: "Baixando foto.jpg…
  // 45%", depois "Salvo em Downloads" com Abrir e Mostrar na pasta. Os botões
  // mandam ao host só o id do download; o caminho fica com o host.
  const MAX_DL_CARDS = 4;
  const dlCards = new Map();
  let dlBox = null;

  function dropCard(id) {
    const card = dlCards.get(id);
    if (!card) return;
    clearTimeout(card.timer);
    card.el.remove();
    dlCards.delete(id);
  }

  function onDownload(d) {
    if (typeof d.id !== "string" || !ASK_ID.test(d.id)) return;
    if (d.state === "canceled") return dropCard(d.id);
    if (!["progress", "done", "failed"].includes(d.state)) return;
    let card = dlCards.get(d.id);
    if (!card) {
      if (!dlBox || !dlBox.isConnected) {
        dlBox = h("div", { class: "wl-dl", role: "region", "aria-label": "Downloads" });
        document.body.appendChild(dlBox);
      }
      card = { el: h("div", { class: "wl-dl-card", role: "status", "aria-live": "polite" }), timer: 0, name: "arquivo", state: "" };
      card.el.addEventListener("mouseenter", () => clearTimeout(card.timer));
      card.el.addEventListener("mouseleave", () => { if (card.state === "done") card.timer = setTimeout(() => dropCard(d.id), 5000); });
      dlCards.set(d.id, card);
      dlBox.appendChild(card.el);
      while (dlCards.size > MAX_DL_CARDS) dropCard(dlCards.keys().next().value);
    }
    if (typeof d.name === "string" && d.name) card.name = d.name;
    clearTimeout(card.timer);
    card.state = d.state;
    const id = d.id;
    const x = h("button", { type: "button", class: "wl-x", "aria-label": "Dispensar", title: "Dispensar", onclick: () => dropCard(id) }, icon(ICONS.close));
    const action = (label, wl) => h("button", { type: "button", class: "wl-btn", onclick: () => send(wl, { id }) }, label);
    card.el.classList.toggle("wl-failed", d.state === "failed");
    if (d.state === "progress") {
      const n = Number(d.percent);
      const pct = d.percent != null && Number.isFinite(n) ? Math.max(0, Math.min(100, Math.round(n))) : null;
      card.el.replaceChildren(
        h("div", { class: "wl-dl-row" }, h("span", { class: "wl-dl-ico", "aria-hidden": "true" }, h("span", { class: "wl-spin" })),
          h("span", { class: "wl-dl-title", title: card.name }, "Baixando " + card.name + "…"), pct == null ? null : h("span", { class: "wl-dl-pct" }, pct + "%"), x),
        h("div", { class: "wl-bar" + (pct == null ? " wl-indet" : "") }, h("span", { style: pct == null ? "" : "width:" + pct + "%" })));
    } else if (d.state === "done") {
      const folder = typeof d.folder === "string" && d.folder ? d.folder : "Downloads";
      card.el.replaceChildren(
        h("div", { class: "wl-dl-row" }, h("span", { class: "wl-dl-ico", "aria-hidden": "true" }, icon(ICONS.check)), h("span", { class: "wl-dl-title", title: card.name }, card.name), x),
        h("div", { class: "wl-dl-sub" }, "Salvo em " + folder),
        h("div", { class: "wl-dl-actions" }, d.canOpen ? action("Abrir", "downloadOpen") : null, action("Mostrar na pasta", "downloadShow")));
      card.timer = setTimeout(() => dropCard(id), 12000);
    } else {
      const why = typeof d.message === "string" && d.message ? d.message : "Não foi possível baixar.";
      card.el.replaceChildren(
        h("div", { class: "wl-dl-row" }, h("span", { class: "wl-dl-ico", "aria-hidden": "true" }, icon(ICONS.warn)), h("span", { class: "wl-dl-title", title: card.name }, "Falha ao baixar " + card.name), x),
        h("div", { class: "wl-dl-sub" }, why + (d.canRetry ? "" : " Baixe de novo pela conversa.")),
        ...(d.canRetry ? [h("div", { class: "wl-dl-actions" }, action("Tentar de novo", "downloadRetry"))] : []));
    }
  }

  // Seção "Downloads" das Configurações, redesenhada quando o host muda a
  // pasta (seletor do Windows) ou outra conta muda o "perguntar".
  let dlSettingsEl = null;
  function downloadsSettings() {
    const d = state.downloads;
    const what = d.ask ? "A cada download: salvar na pasta padrão, escolher onde ou abrir."
      : d.action === "saveAs" ? "Desligado: abre sempre a caixa Salvar como."
      : "Desligado: salva direto na pasta padrão.";
    dlSettingsEl = h("div", { "data-wl-downloads": "" },
      switchRow("Perguntar onde salvar cada arquivo", what, d.ask, (v) => {
        d.ask = v;
        // Desligado aqui, salva direto ("Salvar como" sempre só pelo pop-up).
        if (!v) d.action = "save";
        save();
        refreshDownloadsSettings();
      }),
      h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Pasta padrão", h("small", { class: "wl-path" }, d.custom ? d.folderPath || d.folderName : "Downloads do Windows")),
        h("button", { type: "button", class: "wl-btn", onclick: () => send("downloadsPickFolder") }, "Alterar…"),
        d.custom ? h("button", { type: "button", class: "wl-btn", onclick: () => send("downloadsResetFolder") }, "Restaurar") : null));
    return dlSettingsEl;
  }
  function refreshDownloadsSettings() {
    if (!dlSettingsEl || !dlSettingsEl.isConnected) return;
    const old = dlSettingsEl;
    const focused = old.contains(document.activeElement) ? [...old.querySelectorAll("input, button")].indexOf(document.activeElement) : -1;
    old.replaceWith(downloadsSettings());
    if (focused >= 0) {
      const again = dlSettingsEl.querySelectorAll("input, button")[focused];
      if (again) again.focus();
    }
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
          h("small", {}, [a.id === "main" ? "Principal" : "", a.same ? "mesmo WhatsApp desta conta (número conectado duas vezes)" : "",
            a.offline ? "desconectada (QR code)" : "", a.unread && !a.same ? unreadText(a.unread) : ""].filter(Boolean).join(" · ") || null)),
        a.id === accounts.self ? null : h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("switchAccount", { id: a.id }); } }, "Abrir"),
        a.id === "main" ? null : h("button", { type: "button", class: "wl-btn", onclick: () => { closeDialog(); send("removeAccount", { id: a.id }); } }, "Remover"))),
      ...accounts.trash.map((r) => h("div", { class: "wl-row", "data-wl-trash": r.id },
        h("span", { class: "wl-label" }, "Conta removida" + (r.removedAt ? " em " + shortDate(r.removedAt) : ""),
          h("small", {}, r.until ? "A sessão fica guardada até " + shortDate(r.until) + "." : "A sessão ainda está guardada.")),
        h("button", { type: "button", class: "wl-btn", onclick: (e) => { e.currentTarget.disabled = true; send("restoreAccount", { id: r.id }); } }, "Restaurar"))),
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
      h("div", { class: "wl-section" }, "Downloads"),
      downloadsSettings(),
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
    if (!backShown() || openDialog || askOpen || document.querySelector(PAGE_DIALOG_SEL)) return;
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
  const ITEM_SEL = "li, [role='menuitem']";
  const DANGER_ITEM = /desconectar|sair|log ?out|sign ?out|apagar|excluir|delete/i;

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
    const items = menuItems(menu);
    const ref = items[items.length - 1];
    if (!ref) return;
    // O modelo é um item comum, não o último (em geral "Desconectar"), que
    // pode ter estilo de ação perigosa.
    const model = items.slice(0, -1).reverse().find((it) => !DANGER_ITEM.test(itemLabel(it))) || ref;
    const item = cloneMenuItem(model) || fallbackMenuItem();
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
    // Se o rótulo copiado não aparecer (classe que o esconde, texto que vem
    // de fora do item), troca pelo item próprio, que sempre mostra o texto.
    requestAnimationFrame(() => {
      if (!item.isConnected || item.matches(".wl-menu-item")) return;
      const label = item.querySelector("[data-wl-sync-label]");
      const box = item.getBoundingClientRect();
      if (box.width < 1) return;
      const r = label && label.getBoundingClientRect();
      if (r && r.width >= 1 && r.height >= 1 && getComputedStyle(label).visibility !== "hidden" && label.textContent.trim()) return;
      const own = fallbackMenuItem();
      own.setAttribute("data-wl-sync", "");
      own.addEventListener("click", choose, true);
      own.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") choose(e); }, true);
      item.replaceWith(own);
    });
  }

  /** Itens do primeiro nível do menu (um <li> pode conter um [role=menuitem]). */
  function menuItems(menu) {
    return [...menu.querySelectorAll(ITEM_SEL)].filter((el) => {
      const outer = el.parentElement && el.parentElement.closest(ITEM_SEL);
      return !outer || !menu.contains(outer);
    });
  }

  /**
   * Nós de texto do rótulo de um item, fora de <svg>: os ícones do WhatsApp
   * trazem <title>ic-...</title> dentro do <svg>, antes do rótulo. Prefere o
   * texto fora de aria-hidden; se todo o texto estiver em aria-hidden (rótulo
   * acessível só no aria-label), aceita esse.
   */
  function labelNodes(root) {
    const collect = (skip) => {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
        acceptNode: (n) => n.nodeValue.trim() && !(n.parentElement && n.parentElement.closest(skip))
          ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT,
      });
      const out = [];
      while (walker.nextNode()) out.push(walker.currentNode);
      return out;
    };
    const visible = collect('svg, [aria-hidden="true"], style, script');
    return visible.length ? visible : collect("svg, style, script");
  }

  function itemLabel(it) {
    return labelNodes(it).map((n) => n.nodeValue).join(" ").trim() || it.getAttribute("aria-label") || "";
  }

  /** Item próprio, com o estilo do WhatsApp Lite: ícone e texto sempre visíveis. */
  function fallbackMenuItem() {
    return h("li", { class: "wl-menu-item", role: "button", tabindex: "-1" }, syncIcon(), h("span", { "data-wl-sync-label": "" }, "Sincronizar"));
  }

  function syncIcon() {
    const svg = icon(ICONS.sync);
    svg.setAttribute("class", "wl-sync-icon");
    return svg;
  }

  /** Copia a aparência de um item nativo: classes e estrutura, sem os ouvintes. */
  function cloneMenuItem(model) {
    if (!model) return null;
    const item = model.cloneNode(true);
    for (const el of [item, ...item.querySelectorAll("*")]) {
      for (const attr of ["id", "data-testid", "aria-label", "title", "aria-selected", "aria-checked", "aria-disabled", "data-icon"]) el.removeAttribute(attr);
    }
    // O rótulo é escolhido antes de trocar o ícone: o <title> do <svg> nativo
    // é texto também, e escrever nele fazia "Sincronizar" sumir com o ícone.
    const texts = labelNodes(item);
    const svgs = [...item.querySelectorAll("svg")];
    const native = svgs[0];
    if (native) {
      const svg = syncIcon();
      for (const attr of ["width", "height"]) if (native.getAttribute(attr)) svg.setAttribute(attr, native.getAttribute(attr));
      svg.setAttribute("class", ((native.getAttribute("class") || "") + " wl-sync-icon").trim());
      native.replaceWith(svg);
    }
    // Setas, marcas e afins do modelo não valem para o Sincronizar.
    for (const extra of svgs.slice(1)) extra.remove();
    if (texts.length) {
      texts[0].nodeValue = "Sincronizar";
      for (const t of texts.slice(1)) t.nodeValue = "";
      texts[0].parentElement.setAttribute("data-wl-sync-label", "");
      return item;
    }
    // Sem rótulo em texto (só aria-label): rótulo próprio ao lado do ícone.
    const icn = item.querySelector(".wl-sync-icon");
    if (!icn) return null;
    let anchor = icn;
    while (anchor.parentElement && anchor.parentElement !== item && anchor.parentElement.children.length === 1) anchor = anchor.parentElement;
    anchor.after(h("span", { "data-wl-sync-label": "", class: "wl-menu-label" }, "Sincronizar"));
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
    // O arquivo segue o caminho de qualquer download (pop-up "Onde salvar?",
    // ou a caixa Salvar como, se for a escolha lembrada).
    const d = state.downloads;
    toast(d.ask || d.action === "saveAs" ? "Tema copiado. Escolha onde salvar o arquivo." : "Tema copiado e salvo em arquivo.");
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
      if (d.wl === "accountRemoved") return onAccountRemoved(d);
      if (d.wl === "accountRestored") return onAccountRestored(d);
      if (d.wl === "ask") return onAsk(d);
      if (d.wl === "askClose") return onAskClose(d.id);
      if (d.wl === "download") return onDownload(d);
      if (d.wl === "update") onUpdate(d);
    });
  }

  // ----------------------------------------------------------- atualização
  // O host procura versão nova ao abrir e a cada 12 horas. Achando, a conta da
  // frente mostra o aviso uma vez; "Depois" fecha até a próxima procura. O
  // botão "Atualizar agora" das configurações só existe com versão nova.
  // `checked`: o host confirmou que não há versão nova (só então a página diz
  // "Atualizado"); `checking`: procura pedida aqui, esperando a resposta.
  const upd = { state: "", version: "", notes: "", percent: null, error: false, checked: false, checking: false, checkFailed: false };
  let checkingTimer = 0;
  let updatePopupLater = false;
  let updateBody = null;
  let updateRowEl = null;
  const UPDATE_FAILED = "Não foi possível baixar ou instalar a atualização. O app continua funcionando nesta versão; tente de novo mais tarde.";

  function onUpdate(d) {
    if (typeof d.version === "string" && d.version) upd.version = d.version;
    // O aviso de "nenhuma" e de erro sai só na conta que pediu e na da frente
    // (`popup`), não em todas as janelas.
    const asked = upd.checking || d.popup === true;
    if (d.state === "none" || d.state === "checkError" || d.state === "available") {
      upd.checking = false;
      clearTimeout(checkingTimer);
    }
    if (d.state === "none") {
      upd.state = "";
      upd.checked = true;
      upd.checkFailed = false;
      // `quiet`: procura automática (ou estado repassado ao recarregar).
      if (!d.quiet && asked) toast("Você já está na versão mais recente (" + appVersion + ").");
    } else if (d.state === "checkError") {
      upd.checkFailed = true;
      if (asked) toast("Não foi possível procurar atualizações agora. Confira a internet e tente de novo.");
    } else if (d.state === "available") {
      upd.state = "available";
      upd.checked = true;
      upd.checkFailed = false;
      upd.notes = typeof d.notes === "string" ? d.notes : "";
      if (d.popup) {
        if (openDialog || askOpen) updatePopupLater = true;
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

  /** Pede ao host para procurar versão nova; a resposta chega em onUpdate. */
  function checkUpdate() {
    if (upd.checking || updating()) return;
    upd.checking = true;
    send("checkUpdate");
    // O host não responde se já estiver instalando: não fica "Procurando…" para sempre.
    clearTimeout(checkingTimer);
    checkingTimer = setTimeout(() => { upd.checking = false; refreshUpdateUi(); }, 60000);
    refreshUpdateUi();
  }

  function startUpdate() {
    upd.error = false;
    upd.state = "progress";
    upd.percent = null;
    send("installUpdate");
    if (!(updateBody && updateBody.isConnected)) openUpdateDialog();
    else refreshUpdateUi();
  }

  function showPendingUpdatePopup() {
    if (updatePopupLater && !openDialog && !askOpen && upd.state === "available") {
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

  /**
   * Linha "Atualizações" das configurações. O lugar do botão à direita sempre
   * diz o estado: "Atualizar agora" com versão nova, o progresso durante a
   * atualização e, em dia, a versão do WhatsApp Lite com "Atualizado"
   * (clicar procura de novo).
   */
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
      return h("div", { class: "wl-row" }, h("span", { class: "wl-label" }, "Atualizando para a versão " + upd.version, h("small", {}, detail)),
        h("span", { class: "wl-ok", "data-wl-update-slot": "" }, h("span", { class: "wl-spin", "aria-hidden": "true" }), upd.percent != null && upd.state === "progress" ? upd.percent + "%" : "Atualizando"));
    }
    if (upd.state !== "failed" && upd.checked && !upd.checking) {
      return h("div", { class: "wl-row" },
        h("span", { class: "wl-label" }, "Atualizações", h("small", {}, "O app procura versão nova ao abrir e a cada 12 horas. Clique na versão para procurar de novo.")),
        h("button", { type: "button", class: "wl-btn wl-ok", "data-wl-update-slot": "", title: "Procurar de novo", "aria-label": "WhatsApp Lite " + appVersion + ", atualizado. Procurar de novo",
          onclick: checkUpdate }, icon(ICONS.check), "WhatsApp Lite " + appVersion + " · Atualizado"));
    }
    return h("div", { class: "wl-row" },
      h("span", { class: "wl-label" }, "Você está na versão " + appVersion, h("small", {}, upd.checking ? "Procurando atualizações…" : "O app procura versão nova ao abrir e a cada 12 horas.")),
      h("button", { type: "button", class: "wl-btn", onclick: checkUpdate, ...(upd.checking ? { disabled: "" } : {}) }, upd.checking ? "Procurando…" : "Procurar atualizações"));
  }

  function refreshUpdateUi() {
    renderUpdateBody();
    renderSettingsItem();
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

  // ------------------------- item do WhatsApp Lite nas Configurações
  // O painel de Configurações do WhatsApp (engrenagem da barra) é uma lista do
  // WhatsApp (React): cada item é um <button role="option"> com data-testid
  // "li-<nome>" ("li-help" é Ajuda, "li-logout" é Desconectar), dentro dele
  // ícone, título e subtítulo. Com Ajuda e Desconectar na tela, entra entre os
  // dois o item do WhatsApp Lite: versão nova, progresso ou "Atualizado".
  // Busca nas configurações esconde Ajuda ou Desconectar: o item sai junto.
  // Se o WhatsApp mudar a lista, o item não aparece; nada mais muda.
  const SET_ITEM_SEL = '[data-testid^="li-"], [data-testid^="settings-drawer-item"], [role="option"]';
  // Itens de onde copiar o visual, na ordem: todos têm título e subtítulo.
  const SET_REFS = ["li-help", "li-keyboard-shortcuts", "li-chats", "li-account", "li-notifications"];
  // Eventos que não podem chegar à lista do WhatsApp (ela trata Enter, setas,
  // foco e passar o mouse como seleção dos itens dela).
  const SET_STOP = ["click", "mousedown", "mouseup", "pointerdown", "pointerup", "mouseover", "mouseout", "keydown", "keyup", "keypress", "focusin", "focusout", "contextmenu"];
  let setItem = null;

  /** Sobe do item até o maior bloco que não contém outro item da lista. */
  function settingsUnit(el) {
    let unit = el;
    while (unit.parentElement && [...unit.parentElement.querySelectorAll(SET_ITEM_SEL)].filter((x) => !x.closest("[data-wl-settings]")).length <= 1
      && !unit.parentElement.matches(SET_ITEM_SEL)) unit = unit.parentElement;
    // Subiu até a raiz: a estrutura não é a esperada.
    return unit.parentElement && unit !== document.body ? unit : null;
  }

  function ensureSettingsItem() {
    const help = document.querySelector('[data-testid="li-help"]');
    const logout = document.querySelector('[data-testid="li-logout"]');
    // Já no lugar (logo depois do bloco da Ajuda): nada a refazer neste quadro.
    const before = setItem && setItem.el.isConnected && setItem.el.previousElementSibling;
    if (help && logout && before && before.contains(help) && !before.contains(logout)) return;
    const unit = help && logout && !help.closest("[data-wl-settings]") ? settingsUnit(help) : null;
    if (!unit || unit.contains(logout)) {
      if (setItem) { setItem.el.remove(); setItem = null; }
      return;
    }
    if (setItem && setItem.el.isConnected && unit.nextElementSibling === setItem.el) return;
    if (setItem) setItem.el.remove();
    setItem = buildSettingsItem(unit) || fallbackSettingsItem();
    const el = setItem.el;
    el.setAttribute("data-wl-settings", "");
    for (const type of SET_STOP) {
      el.addEventListener(type, (e) => {
        e.stopPropagation();
        if (type === "click") { e.preventDefault(); chooseSettingsItem(); }
        else if (type === "keydown" && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); chooseSettingsItem(); }
      });
    }
    unit.after(el);
    renderSettingsItem();
  }

  /** Bloco com um texto só: o elemento mais externo cujo texto é só aquele. */
  function textBlock(node, root) {
    let el = node.parentElement;
    while (el.parentElement && el !== root && el.parentElement !== root && el.parentElement.textContent.trim() === node.nodeValue.trim()) el = el.parentElement;
    return el;
  }

  /** Copia o visual de um item nativo com título e subtítulo; null se não der. */
  function buildSettingsItem(unit) {
    const ref = SET_REFS.map((id) => document.querySelector('[data-testid="' + id + '"]')).find(Boolean);
    if (!ref) return null;
    const refUnit = ref.getAttribute("data-testid") === "li-help" ? unit : settingsUnit(ref);
    if (!refUnit) return null;
    const el = refUnit.cloneNode(true);
    // Sem identidade nem estado do original (cloneNode já não leva ouvintes
    // nem as propriedades internas do React).
    for (const x of [el, ...el.querySelectorAll("*")]) {
      for (const attr of ["id", "data-testid", "data-tab", "aria-label", "aria-labelledby", "aria-describedby", "aria-selected", "aria-current",
        "aria-disabled", "title", "disabled", "role", "tabindex", "data-icon"]) x.removeAttribute(attr);
    }
    // O ícone sai antes de procurar os textos: os ícones do WhatsApp têm
    // <title> dentro do <svg>, e esse texto não é o título do item.
    const native = el.querySelector("svg");
    let svg = null;
    if (native) {
      svg = icon(ICONS.download);
      for (const attr of ["width", "height"]) if (native.getAttribute(attr)) svg.setAttribute(attr, native.getAttribute(attr));
      svg.setAttribute("class", ((native.getAttribute("class") || "") + " wl-set-icon").trim());
      native.replaceWith(svg);
    }
    const blocks = [];
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const t = walker.currentNode;
      if (!t.nodeValue.trim() || t.parentElement.closest("svg")) continue;
      const block = textBlock(t, el);
      if (!blocks.includes(block)) blocks.push(block);
    }
    if (blocks.length < 2) return null;
    for (const extra of blocks.slice(2)) extra.remove();
    const button = el.matches("button") ? el : el.querySelector("button") || el;
    if (button.tagName === "BUTTON") button.setAttribute("type", "button");
    else button.setAttribute("role", "button");
    button.setAttribute("tabindex", "0");
    return { el, button, title: blocks[0], sub: blocks[1], svg };
  }

  /** O item desenhado aqui, com as cores do tema, quando a cópia não serve. */
  function fallbackSettingsItem() {
    const svg = icon(ICONS.download);
    svg.setAttribute("class", "wl-set-icon");
    const title = h("span", { class: "wl-set-title" });
    const sub = h("span", { class: "wl-set-sub" });
    const el = h("button", { type: "button", tabindex: "0", class: "wl-set-item" }, svg, h("span", { class: "wl-set-text" }, title, sub));
    return { el, button: el, title, sub, svg };
  }

  /** Troca o texto de um bloco mantendo os elementos (e o estilo) dele. */
  function setBlockText(block, text) {
    const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    if (!nodes.length) return void block.append(text);
    nodes[0].nodeValue = text;
    for (const n of nodes.slice(1)) n.nodeValue = "";
  }

  /** Título, subtítulo e ícone conforme o estado da atualização. */
  function settingsItemState() {
    const v = upd.version;
    if (upd.state === "available") return { kind: "new", icon: ICONS.download, title: "Atualizar o WhatsApp Lite",
      sub: "Versão " + v + " disponível (você está na " + appVersion + ")" };
    if (upd.state === "failed") return { kind: "new", icon: ICONS.download, title: "Atualizar o WhatsApp Lite",
      sub: "A atualização não terminou. Clique para tentar de novo." };
    if (upd.state === "waitingCall") return { kind: "busy", icon: ICONS.download, title: "Atualizando o WhatsApp Lite",
      sub: "Versão " + v + ": começa quando a chamada terminar" };
    if (upd.state === "progress") return { kind: "busy", icon: ICONS.download, title: "Atualizando o WhatsApp Lite",
      sub: "Baixando a versão " + v + (upd.percent != null ? ": " + upd.percent + "%" : "…") };
    if (upd.state === "installing") return { kind: "busy", icon: ICONS.download, title: "Atualizando o WhatsApp Lite",
      sub: "Instalando a versão " + v + "; o app vai reiniciar" };
    const title = "WhatsApp Lite " + appVersion;
    if (upd.checking) return { kind: "check", icon: ICONS.sync, title, sub: "Procurando atualizações…" };
    if (upd.checked) return { kind: "ok", icon: ICONS.check, title, sub: "Atualizado" };
    if (upd.checkFailed) return { kind: "check", icon: ICONS.sync, title, sub: "Não deu para procurar agora. Clique para tentar de novo." };
    return { kind: "check", icon: ICONS.sync, title, sub: "Clique para procurar atualizações" };
  }

  function renderSettingsItem() {
    if (!setItem || !setItem.el.isConnected) return;
    const st = settingsItemState();
    if (setItem.kind !== st.kind && setItem.svg) {
      for (const p of [...setItem.svg.querySelectorAll("path")]) p.remove();
      for (const d of st.icon) {
        const p = document.createElementNS(SVG_NS, "path");
        p.setAttribute("d", d);
        setItem.svg.appendChild(p);
      }
    }
    setItem.kind = st.kind;
    setBlockText(setItem.title, st.title);
    setBlockText(setItem.sub, st.sub);
    setItem.el.classList.toggle("wl-set-new", st.kind === "new");
    setItem.button.setAttribute("aria-label", st.title + ". " + st.sub);
    setItem.button.toggleAttribute("aria-busy", st.kind === "busy" || upd.checking);
  }

  function chooseSettingsItem() {
    if (upd.state === "available" || upd.state === "failed") startUpdate();
    else if (updating()) { if (!(updateBody && updateBody.isConnected)) openUpdateDialog(); }
    else checkUpdate();
  }

  // Menus de contexto (botão direito e ⋮) às vezes nascem mais altos que a
  // janela e ficam cortados. Aqui eles ganham altura máxima com rolagem e, se
  // ainda transbordarem embaixo, sobem para caber. A conta se refaz a cada
  // quadro e se estabiliza sozinha, sem tremer.
  const FIT_MARGIN = 8;
  function fitMenus() {
    const vh = window.innerHeight;
    const cap = vh - FIT_MARGIN * 2;
    for (const menu of document.querySelectorAll('[role="application"] ul, ul[role="menu"], [role="menu"]')) {
      if (menu.closest('[data-wl-rail], .wl-backdrop, [data-wl-pane]')) continue;
      if (menu.querySelectorAll('li, [role="menuitem"]').length < 2) continue;  // não é menu
      if (menu.style.maxHeight !== cap + "px") {
        menu.style.maxHeight = cap + "px";
        menu.style.overflowY = "auto";
        menu.style.overscrollBehavior = "contain";
      }
      if (menu.getBoundingClientRect().height < 1) continue;
      // Sobe o menu se ainda corta embaixo. Empurra o container posicionado por
      // transform, que funciona tanto quando o WhatsApp usa top/left quanto
      // quando usa transform. O empurrão é incremental e converge num quadro.
      let host = menu.parentElement;
      while (host && host !== document.body) {
        const pos = getComputedStyle(host).position;
        if (pos === "absolute" || pos === "fixed") break;
        host = host.parentElement;
      }
      if (!host || host === document.body) host = menu;
      const r = host.getBoundingClientRect();
      let shift = 0;
      if (r.bottom > vh - FIT_MARGIN) shift = vh - FIT_MARGIN - r.bottom;  // negativo: sobe
      if (r.top + shift < FIT_MARGIN) shift = FIT_MARGIN - r.top;  // sem passar do topo
      if (Math.abs(shift) >= 1) {
        if (host.dataset.wlFitBase === undefined) host.dataset.wlFitBase = host.style.transform || "";
        const total = (parseFloat(host.dataset.wlFitY || "0") + shift).toFixed(1);
        host.dataset.wlFitY = total;
        host.style.transform = (host.dataset.wlFitBase + ` translateY(${total}px)`).trim();
      }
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
    ensureSettingsItem();
    fitMenus();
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
      checkLoginSoon();
      if (!scheduled) { scheduled = true; requestAnimationFrame(tick); }
    }).observe(document.body, { childList: true, subtree: true });
  }

  applyState();
  if (document.body) start();
  else document.addEventListener("DOMContentLoaded", start, { once: true });
})
