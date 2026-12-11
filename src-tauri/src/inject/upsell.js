// Injeta apenas CSS: esconde chamadas para baixar o app nativo.
// Não lê nem altera conversas.
(() => {
  if (location.origin !== "https://web.whatsapp.com") return;

  // Nenhum seletor usa classes ofuscadas. Cada bloco é uma regra independente:
  // se o WhatsApp mudar a página, o pior caso é o banner voltar a aparecer.
  const CSS = `
    /* Tela de QR: o cartão inteiro "Download WhatsApp for Windows".
       Validado na tela de login. Só existe onde há o QR, e nunca o esconde. */
    :has([data-testid="link-device-qr-code"])
      > div:has([data-testid="download-native-client-button"]):not(:has([data-testid="link-device-qr-code"])) {
      display: none !important;
    }

    /* Os botões de download, onde quer que apareçam. */
    [data-testid="download-native-client-button"],
    [data-testid="download-native-client-button-inline"] {
      display: none !important;
    }

    /* Links para baixar o app. Não validados (não há nenhum na tela de login).
       A exclusão mantém visíveis links iguais enviados dentro de mensagens. */
    :is(
      a[href*="whatsapp.com/download"],
      a[href^="ms-windows-store:"],
      a[href*="get.microsoft.com/"],
      a[href*="apps.microsoft.com/"]
    ):not(#main *, [data-id] *, .copyable-text *) {
      display: none !important;
    }
  `;

  const apply = () => {
    if (!document.documentElement || document.getElementById("wl-upsell-css")) return;
    const style = document.createElement("style");
    style.id = "wl-upsell-css";
    style.textContent = CSS;
    (document.head || document.documentElement).appendChild(style);
  };

  apply();
  document.addEventListener("DOMContentLoaded", apply, { once: true });
})();
