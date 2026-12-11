# WhatsApp Lite

Cliente leve do WhatsApp Web para Windows 10/11. Ele usa o WebView2, que já vem com o Windows, então não é um Electron. O app é mais leve e mais silencioso que o WhatsApp Desktop oficial, e lembra todas as suas preferências.

## Baixar e instalar (1 minuto)

1. Baixe o instalador: **[WhatsApp-Lite-Setup.exe](https://github.com/JonasaAugusto/wppcleanoptmized/releases/latest/download/WhatsApp-Lite-Setup.exe)** (1,2 MB). O link sempre aponta para a versão mais recente; as versões anteriores ficam em [Releases](https://github.com/JonasaAugusto/wppcleanoptmized/releases).
2. Dê dois cliques no arquivo baixado.
   - Se aparecer o aviso azul do Windows ("O Windows protegeu o computador"), clique em **Mais informações → Executar assim mesmo**. O aviso aparece porque o instalador não tem assinatura digital paga.
3. Pronto. O app abre e cria um atalho no Menu Iniciar. Escaneie o QR code com o celular uma vez (WhatsApp → Aparelhos conectados) e o login fica salvo.

Não precisa de permissão de administrador: o app é instalado só para o seu usuário. Para desinstalar, use *Configurações do Windows → Apps → WhatsApp Lite*.

> Requisito: o **Microsoft Edge WebView2 Runtime**, que já vem instalado no Windows 11 e nas versões atualizadas do Windows 10. Se faltar, o instalador baixa sozinho.

## O que ele faz

| Recurso | Como usar |
|---|---|
| **Desfoque de privacidade** | Ícone de olho cortado na barra da esquerda, logo abaixo do Meta AI. Desfoque **nomes**, **mensagens** e **fotos**, em qualquer combinação. Ajuste a intensidade e escolha se passar o mouse revela o conteúdo. `Ctrl+Shift+X` liga/desliga tudo. |
| **Tema com suas cores** | Ícone de paleta, embaixo na barra da esquerda. Escolha a cor de 11 áreas (fundo, balões enviado/recebido, textos, destaque, etc.) ou use um tema pronto (Grafite, Meia-noite, OLED, Lavanda). |
| **Largura da lista de conversas** | Arraste a borda direita da lista. Um duplo clique na borda volta à largura padrão. |
| **Tamanho do texto** | `Ctrl +`, `Ctrl −` e `Ctrl 0`. |
| **Tudo fica salvo** | Tema, desfoque, largura da lista, zoom, tamanho e posição da janela voltam como você deixou. |
| **Bandeja do sistema** | Fechar a janela deixa o app na bandeja, e as notificações continuam chegando. O ícone mostra quantas mensagens não lidas há. Clique com o botão direito para *Iniciar com o Windows* ou *Sair*. |
| **Links** | Links externos abrem no seu navegador padrão. |

As preferências ficam em `%APPDATA%\dev.local.whatsapplite\settings.json`.

## Compilar a partir do código

Requisitos: [Rust](https://rustup.rs) (stable), [Node.js](https://nodejs.org) 18+ e as *Build Tools* do Visual Studio (C++).

```powershell
git clone https://github.com/JonasaAugusto/wppcleanoptmized.git
cd wppcleanoptmized
npm install
npm run dev      # roda em modo de desenvolvimento
npm run build    # gera o instalador em src-tauri/target/release/bundle/nsis/
npm test         # testes do Rust
```

## Privacidade e segurança

- O app só carrega `https://web.whatsapp.com`. Qualquer outro endereço abre no navegador.
- Câmera, microfone e notificações são liberados apenas para o WhatsApp.
- Não há telemetria. O app não lê nem envia o conteúdo das suas conversas. O desfoque e o tema são só CSS aplicado na tela.

---

Projeto pessoal, sem relação com o WhatsApp ou a Meta. "WhatsApp" e o logotipo são marcas registradas da Meta Platforms, Inc.
