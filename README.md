# WhatsApp Lite

Cliente leve do WhatsApp Web para Windows 10/11. Ele usa o WebView2, que já vem com o Windows, então não é um Electron. O app é mais leve e mais silencioso que o WhatsApp Desktop oficial, e lembra todas as suas preferências.

## Baixar e instalar (1 minuto)

1. Baixe o instalador: **[WhatsApp-Lite-Setup.exe](https://github.com/JonasaAugusto/wppcleanoptmized/releases/latest/download/WhatsApp-Lite-Setup.exe)** (2,0 MB). O link sempre aponta para a versão mais recente; as versões anteriores ficam em [Releases](https://github.com/JonasaAugusto/wppcleanoptmized/releases).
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
| **Silenciar sons** | Sons de mensagem e toque de chamada podem ser desligados separadamente. O áudio das chamadas e as mensagens de voz continuam normais. |
| **Modo apresentação** | `Ctrl+Shift+P` desfoca nomes, mensagens e fotos de uma vez, para compartilhar a tela. |
| **Bloqueio com senha** | Bloqueie ao abrir, depois de X minutos sem usar o PC ou na hora com `Ctrl+Shift+L`. A senha fica só como hash PBKDF2-SHA256 (600 mil iterações) e é verificada fora da página. Depois de 3 erros, a espera para tentar de novo vai crescendo. Não bloqueia sozinho durante uma chamada. |
| **Exportar/importar tema** | Salve suas cores num `.json` e carregue em outro PC. |
| **Largura por modo** | A lista de conversas lembra uma largura para a janela normal e outra para a maximizada. |
| **Menos memória na bandeja** | Escondido, o app avisa o Chromium para liberar caches (alvo de memória baixo). As mensagens e chamadas continuam chegando. |
| **Atualização automática** | Ao abrir, o app procura uma versão nova e oferece instalar. Só aceita pacotes assinados. |
| **Bandeja do sistema** | Fechar a janela deixa o app na bandeja, e as notificações continuam chegando. O ícone mostra quantas mensagens não lidas há. Clique com o botão direito para *Iniciar com o Windows* ou *Sair*. |
| **Links** | Links externos abrem no seu navegador padrão. |

As preferências ficam em `%APPDATA%\dev.local.whatsapplite\settings.json`.

## Desempenho (medido, não estimado)

Medido em 11/12/2026 num Windows 11 Pro, com a mesma conta logada nos dois apps, cada um aberto sozinho. A RAM é a soma de todos os processos do app (incluindo os do WebView2), 45 s depois de abrir.

| | WhatsApp Lite 1.1 | WhatsApp Desktop oficial 2.2647 |
|---|---|---|
| Download | **2,0 MB** (instalador) | Microsoft Store |
| Espaço em disco | **~5 MB** (exe) | 219 MB |
| Tempo até a janela aparecer | **4,4 s** | 6,3 s |
| RAM privada logo após abrir | 920 MB | **491 MB** |
| Processos | 8 | 7 |

O que esses números mostram:
- **Tamanho e abertura:** o Lite é cerca de 40× menor em disco e abre a janela cerca de 30% mais rápido. Ele usa o WebView2, que já vem no Windows, em vez de trazer um navegador próprio.
- **RAM:** nesta medição, logo depois de abrir, o Lite usou **mais** memória que o app oficial. O Lite roda o WhatsApp Web completo, que nos primeiros segundos sincroniza as conversas. O app oficial usa partes nativas. Para reduzir isso, o Lite libera memória quando está escondido na bandeja. Novas medições, com o app ocioso por mais tempo e na bandeja, entram aqui conforme forem feitas.

Como medir no seu PC: some o *working set privado* de `whatsapp-lite.exe` e de todos os `msedgewebview2.exe` filhos dele (Gerenciador de Tarefas → Detalhes, ou `Get-Process` + `Win32_Process.ParentProcessId` no PowerShell).

### Otimizações no código

- **Sem Electron:** o Lite usa Tauri 2 + Rust com o WebView2 do sistema. O binário tem cerca de 5 MB, compilado com LTO, `opt-level = "s"`, `panic = "abort"` e símbolos removidos.
- **Script injetado único**, em JS puro e sem framework (cerca de 30 KB). Usa um único `MutationObserver`, agrupado por quadro (`requestAnimationFrame`).
- **Tema e desfoque só em CSS**, trocando variáveis no `<html>`. Nenhum elemento do WhatsApp é removido ou reescrito.
- **Segundo plano:** escondida, a webview fica invisível para o Chromium, com alvo de memória baixo. O app não usa suspensão, para não perder mensagens e chamadas.
- **Preferências em um arquivo JSON**, gravado de forma atômica (arquivo temporário + rename) e revalidado no Rust.

## Qualidade

- 22 testes automatizados em Rust: regras de origem, permissões, preferências, hash de senha e espera após erros.
- **CI no GitHub Actions** a cada push: `cargo fmt --check`, `clippy -D warnings`, testes e checagem de sintaxe dos scripts injetados.
- **Release** pelo workflow manual *Release*. Ele compila, assina e publica o instalador e o `latest.json` do atualizador. Precisa dos secrets `TAURI_SIGNING_PRIVATE_KEY` e `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

## Compilar a partir do código

Requisitos: [Rust](https://rustup.rs) (stable), [Node.js](https://nodejs.org) 18+ e as *Build Tools* do Visual Studio (C++).

```powershell
git clone https://github.com/JonasaAugusto/wppcleanoptmized.git
cd wppcleanoptmized
npm install
npm run dev      # roda em modo de desenvolvimento
npm run build    # gera o instalador em src-tauri/target/release/bundle/nsis/
npm test         # testes do Rust
# instalador assinado (atualizações): defina TAURI_SIGNING_PRIVATE_KEY com o caminho da chave
```

## Privacidade e segurança

- O app só carrega `https://web.whatsapp.com`. Qualquer outro endereço abre no navegador.
- Câmera, microfone e notificações são liberados apenas para o WhatsApp.
- Não há telemetria. O app não lê nem envia o conteúdo das suas conversas. O desfoque e o tema são só CSS aplicado na tela.

---

Projeto pessoal, sem relação com o WhatsApp ou a Meta. "WhatsApp" e o logotipo são marcas registradas da Meta Platforms, Inc.
