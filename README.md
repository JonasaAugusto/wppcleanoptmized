# WhatsApp Lite

Cliente leve do WhatsApp Web para Windows 10/11. Ele usa o WebView2, que já vem com o Windows, então não é um Electron. O app é menor e mais silencioso que o WhatsApp Desktop oficial, ocupa menos RAM quando está em segundo plano e lembra todas as suas preferências.

## Baixar e instalar (1 minuto)

1. Baixe o instalador: **[WhatsApp-Lite-Setup.exe](https://github.com/JonasaAugusto/wppcleanoptmized/releases/latest/download/WhatsApp-Lite-Setup.exe)** (2,0 MB). O link sempre aponta para a versão mais recente; as versões anteriores ficam em [Releases](https://github.com/JonasaAugusto/wppcleanoptmized/releases).
2. Dê dois cliques no arquivo baixado.
   - Se aparecer o aviso azul do Windows ("O Windows protegeu o computador"), clique em **Mais informações → Executar assim mesmo**. O aviso aparece porque o instalador não tem certificado digital pago.
3. Pronto. O app abre e cria um atalho no Menu Iniciar. Escaneie o QR code com o celular uma vez (WhatsApp → Aparelhos conectados) e o login fica salvo.

Não precisa de permissão de administrador: o app é instalado só para o seu usuário. Para desinstalar, use *Configurações do Windows → Apps → WhatsApp Lite*.

> Requisito: o **Microsoft Edge WebView2 Runtime**, que já vem instalado no Windows 11 e nas versões atualizadas do Windows 10. Se faltar, o instalador baixa sozinho.

## O que ele faz

| Recurso | Como usar |
|---|---|
| **Várias contas** | Botão do WhatsApp com **+**, na cor de destaque do tema, embaixo na barra da esquerda (entre a galeria e a sua foto). Cada clique abre o QR code de mais uma conta, sem limite. As outras contas aparecem como fotos acima da sua, com o número de mensagens não lidas; clique para trocar, botão direito para remover. Cada conta tem a sua sessão separada, e o tema, o desfoque, os sons e o bloqueio valem para todas. |
| **Sincronizar** | No menu **⋮** da lista de conversas (e nas configurações do app). Recarrega o WhatsApp Web da conta aberta de forma limpa, sem sair dela, para ele reconectar e receber do celular o que estiver faltando. Veja [o que ele resolve](#sincronizar-o-que-resolve-e-o-que-não-resolve). |
| **Desfoque de privacidade** | Ícone de olho cortado na barra da esquerda, logo abaixo do Meta AI. Desfoque **nomes**, **mensagens** e **fotos**, em qualquer combinação. Nas respostas, o nome do contato citado, a prévia e a barra "respondendo a" também ficam desfocados, assim como o remetente nos grupos. Ajuste a intensidade e escolha se passar o mouse revela o conteúdo. `Ctrl+Shift+X` liga/desliga tudo. |
| **Tema com suas cores** | Ícone de paleta, embaixo na barra da esquerda. Escolha a cor de 11 áreas (fundo, balões enviado/recebido, textos, destaque, etc.) ou use um tema pronto (Grafite, Meia-noite, OLED, Lavanda). |
| **Largura da lista de conversas** | Arraste a borda direita da lista. Um duplo clique na borda volta à largura padrão. |
| **Tamanho do texto** | `Ctrl +`, `Ctrl −` e `Ctrl 0`. |
| **Tudo fica salvo** | Tema, desfoque, largura da lista, zoom, tamanho e posição da janela voltam como você deixou. |
| **Silenciar sons** | Sons de mensagem e toque de chamada podem ser desligados separadamente. O áudio das chamadas e as mensagens de voz continuam normais. |
| **Modo apresentação** | `Ctrl+Shift+P` desfoca nomes, mensagens e fotos de uma vez, para compartilhar a tela. Vale para todas as contas enquanto estiver ligado. |
| **Bloqueio com senha** | Uma senha para o app inteiro: bloqueado, nenhuma conta aparece. Bloqueie ao abrir, depois de X minutos sem usar o PC ou na hora com `Ctrl+Shift+L`. A senha fica só como hash PBKDF2-SHA256 (600 mil iterações) e é verificada fora da página. Depois de 3 erros, a espera para tentar de novo vai crescendo. Não bloqueia sozinho durante uma chamada. |
| **Exportar/importar tema** | Salve suas cores num `.json` e carregue em outro PC. |
| **Largura por modo** | A lista de conversas lembra uma largura para a janela normal e outra para a maximizada. |
| **Menos memória em segundo plano** | Na bandeja, ou com a janela aberta mas sem foco há 1 minuto, o app devolve memória ao Windows (alvo de memória baixo do WebView2). As mensagens e chamadas continuam chegando. |
| **Atualização automática** | Ao abrir e a cada 12 horas, o app procura uma versão nova. Se houver, aparece o aviso **Nova atualização disponível**, com a versão e um resumo do que mudou: **Atualizar agora** baixa, instala e reinicia o app sozinho, mostrando o progresso; **Depois** fecha o aviso até a próxima procura. Nas Configurações do próprio WhatsApp (entre **Ajuda** e **Desconectar**) e nas configurações do app, o mesmo lugar mostra **Atualizar o WhatsApp Lite** (um clique instala) quando há versão nova, o progresso durante a atualização e, em dia, **WhatsApp Lite *versão* · Atualizado** (clicar procura de novo). Com uma chamada em andamento, a atualização espera ela terminar. Contas, conversas e preferências continuam como estão. O app só instala pacotes publicados por este projeto, conferidos com a chave pública que vem dentro dele. |
| **Bandeja do sistema** | Fechar a janela deixa o app na bandeja, e as notificações continuam chegando. O ícone mostra quantas mensagens não lidas há, somando todas as contas. Clique com o botão direito para *Iniciar com o Windows* ou *Sair*. |
| **Links** | Links externos abrem no seu navegador padrão. |

As preferências ficam em `%APPDATA%\dev.local.whatsapplite\settings.json` e a lista de contas em `accounts.json`, na mesma pasta.

## Várias contas

- **Separadas de verdade.** Cada conta extra usa o seu próprio perfil do WebView2 (`%LOCALAPPDATA%\dev.local.whatsapplite\EBWebView\WV2Profile_<id>`): cookies, IndexedDB, armazenamento local, cache e *service worker* ficam isolados. A conta principal continua no perfil de sempre, então quem atualiza não precisa escanear o QR de novo. Antes de abrir o WhatsApp numa conta nova, o app confere que o perfil separado foi mesmo criado; um WebView2 Runtime antigo demais (anterior ao 101) não separa perfis, e aí o app avisa e não abre a conta.
- **Só uma na frente.** A conta em foco fica visível. As outras ficam escondidas e com o alvo de memória baixo do WebView2 (o mesmo modo da bandeja), mas rodando: **mensagens, notificações e chamadas continuam chegando em todas**. Clicar numa notificação traz a conta que a mostrou. O app não suspende as outras contas, porque suspender pararia as notificações.
- **Custo de memória.** Os perfis dividem o processo do navegador, o da GPU e o de rede do WebView2, então uma conta extra custa basicamente o processo da página dela e o do *service worker*, não um navegador inteiro. Esse custo **ainda não foi medido** com várias contas. Como referência, medida com uma conta só (tabela abaixo): o processo da página do WhatsApp Web reserva cerca de 450 MB, e o app inteiro em segundo plano ficou entre 153 e 255 MB de RAM em uso.
- **Ao abrir o app**, a conta que estava na frente abre primeiro e as outras sobem uma de cada vez, a cada 3 segundos.
- **Desistir de uma conta nova:** na tela do QR code, **← Voltar** (ou `Esc`) leva de volta à conta anterior; se o QR code nunca foi lido, a conta nova é descartada e a sessão dela neste computador é apagada (na hora ou na próxima abertura do app). Uma conta já vinculada que caiu no QR code só fica para trás, ainda na barra, sem foto. A conta principal deslogada também tem **Voltar** quando há outra conta conectada; o dela nunca apaga nada.
- **O mesmo número conectado duas vezes** (o QR code de uma conta nova lido pelo celular de uma conta que já estava aberta): a cópia não aparece na barra, as não lidas não contam em dobro e o app oferece removê-la numa caixa do Windows.
- **Remover uma conta** apaga a sessão dela só neste computador, depois de uma confirmação do Windows; as outras não mudam. Para o celular também tirar o computador da lista de aparelhos conectados, use antes ⋮ → Desconectar dentro da conta. A conta principal sai pelo próprio ⋮ → Desconectar.

## Sincronizar: o que resolve e o que não resolve

O histórico de conversas vem do celular e dos servidores do WhatsApp. Nenhum app de computador consegue buscá-lo por conta própria. O **Sincronizar** faz o que está ao alcance do app:

1. cancela o registro do *service worker* do WhatsApp Web, para a versão atual dele ser instalada de novo;
2. apaga só o cache HTTP do perfil daquela conta (arquivos do próprio WhatsApp Web, que são baixados de novo);
3. recarrega a página, que reconecta e recebe do celular o que estiver faltando. Um aviso mostra "Sincronizando…" e depois "Conversas sincronizadas".

Ele **não sai da conta** e não toca em cookies, IndexedDB, armazenamento local nem no Cache Storage, onde ficam a sessão e as mensagens. Age só na conta aberta; as outras não são recarregadas. Não roda com uma chamada aberta.

**Resolve:** conversas que pararam de atualizar no computador, mensagens que chegaram no celular e não apareceram aqui, WhatsApp Web preso numa versão antiga.

**Não resolve:** conversas desatualizadas **no próprio celular** (o app não tem acesso a ele: mantenha o WhatsApp do celular aberto e com internet) e mensagens antigas que o celular nunca enviou ao computador (role até o início da conversa e use o pedido do WhatsApp para buscar mensagens mais antigas no celular).

## Desempenho (medido, não estimado)

Medido em 11/12/2026 num Windows 11 Pro (16 GB, com outros programas abertos e cerca de 1 GB de RAM livre), com a mesma conta logada nos dois apps, cada um aberto sozinho. Os números são a soma de todos os processos do app, incluindo os do WebView2. Cada faixa mostra o menor e o maior valor das execuções (de 1 a 4 por situação).

Duas medidas de memória aparecem na tabela:
- **RAM em uso** (*working set*): memória física ocupada naquele momento. A parte privada dela é a coluna "Memória" do Gerenciador de Tarefas.
- **Memória reservada** (*commit* privado): tudo o que o app alocou, esteja na RAM ou no arquivo de paginação.

| | WhatsApp Lite 1.1 | WhatsApp Lite 1.2 | WhatsApp Desktop oficial 2.2647 |
|---|---|---|---|
| Download | 2,0 MB | **2,0 MB** (instalador) | Microsoft Store |
| Espaço em disco | ~5 MB | **~5 MB** (exe) | 219 MB |
| Tempo até a janela aparecer | 2,0 a 4,6 s | **2,7 a 4,4 s** | 3,5 a 9,0 s |
| Processos | 8 | 8 | 7 a 8 |
| **Janela em uso (com foco), de 45 s a 150 s** | | | |
| RAM em uso | 1018 a 1150 MB | 813 a 816 MB | 751 a 779 MB |
| RAM privada (Gerenciador de Tarefas) | 569 a 662 MB | 459 a 471 MB | **262 a 289 MB** |
| **Janela aberta, sem foco há 2 a 3 min** | | | |
| RAM em uso | 1112 a 1123 MB | **153 a 255 MB** | 746 a 799 MB |
| RAM privada (Gerenciador de Tarefas) | 620 a 632 MB | **59 a 100 MB** | 258 a 274 MB |
| **Janela fechada (bandeja), depois de 60 a 75 s** | | | |
| RAM em uso | 212 MB | 211 a 348 MB | o app encerra |
| RAM privada (Gerenciador de Tarefas) | 74 MB | 80 a 156 MB | o app encerra |
| **Memória reservada (commit), em qualquer situação** | 721 a 907 MB | 749 a 827 MB | **454 a 538 MB** |

O que esses números mostram:
- **Tamanho e abertura:** o Lite é cerca de 40× menor em disco e, na maioria das execuções, mostra a janela antes do app oficial. Ele usa o WebView2, que já vem no Windows, em vez de trazer um navegador próprio.
- **Em segundo plano o Lite 1.2 ocupa bem menos RAM que o oficial.** Depois de 1 minuto sem foco, a janela continua aberta e recebendo mensagens, mas o app devolve a memória ao Windows: de 153 a 255 MB, contra 746 a 799 MB do oficial e mais de 1,1 GB do Lite 1.1. Como um mensageiro passa quase o tempo todo em segundo plano, é a situação mais comum.
- **Com a janela em uso, o Lite ainda perde.** A RAM total ficou um pouco acima da do oficial (813 a 816 MB contra 751 a 779 MB) e a parte privada é bem maior (459 a 471 MB contra 262 a 289 MB). Ainda assim, são de 200 a 340 MB de RAM em uso a menos que no Lite 1.1. Esta situação do Lite 1.2 foi medida em uma única execução.
- **Na memória reservada o Lite perde em qualquer situação, e a versão 1.2 não mudou isso.** O Lite roda o WhatsApp Web completo: só o processo da página reserva cerca de 450 MB, com 9 *web workers* (5 deles do WebAssembly das chamadas) e um segundo processo para o *service worker*. O app oficial carrega uma variante da página com chamadas em código nativo, e o processo da página dele reserva cerca de 175 MB. Nenhuma flag do Chromium testada reduziu isso sem quebrar algo (veja abaixo).
- **Na bandeja o Lite 1.2 não melhorou em relação ao 1.1:** o mecanismo é o mesmo. O app oficial não tem esse modo na configuração testada: ao fechar a janela, os processos dele terminaram.
- **Custo do modo de segundo plano:** a memória devolvida vai para o arquivo de paginação. Ao voltar para a janela, o Windows traz de volta o que for usado, o que pode causar um pequeno atraso no primeiro clique.

Como medir no seu PC: some o *working set* (ou o *working set privado*) de `whatsapp-lite.exe` e de todos os `msedgewebview2.exe` filhos dele (Gerenciador de Tarefas → Detalhes, ou `Get-Process` + `Win32_Process.ParentProcessId` no PowerShell).

### O que foi testado e descartado

Cada item foi medido da mesma forma. Nenhum reduziu a memória além da variação normal entre execuções (cerca de ±80 MB na memória reservada), então nenhum entrou no app:
- `--js-flags=--scavenger_max_new_space_capacity_mb=8` (usada pelo app oficial) e `--js-flags=--optimize-for-size`.
- Pressão de memória simulada (`msWebView2SimulateMemoryPressureWhenInactive`) e `--enable-low-end-device-mode`.
- Desligar o processo reserva do Chromium (`SpareRendererForSitePerProcess`): o segundo processo é do *service worker* do WhatsApp, não um reserva.
- `--js-flags=--lite-mode` baixou a memória reservada em cerca de 150 MB, mas desliga o WebAssembly (usado nas chamadas) e deixou o JavaScript cerca de 6× mais lento num teste simples. Descartada.
- Desligar preenchimento automático, salvar senhas, checagem de reputação e prevenção de rastreamento não mudou a memória de forma mensurável. Ficou no app porque são recursos que ele não usa.
- A verificação de atualização não é a causa: o processo do próprio app (Rust, com bandeja e atualizador) reserva 8 MB. O resto é do WebView2.

### Otimizações no código

- **Sem Electron:** o Lite usa Tauri 2 + Rust com o WebView2 do sistema. O binário tem cerca de 5 MB, compilado com LTO, `opt-level = "s"`, `panic = "abort"` e símbolos removidos.
- **Script injetado único**, em JS puro e sem framework (cerca de 55 KB). Usa um único `MutationObserver`, agrupado por quadro (`requestAnimationFrame`).
- **Tema e desfoque só em CSS**, trocando variáveis no `<html>`. Nenhum elemento do WhatsApp é removido ou reescrito.
- **Segundo plano:** escondida na bandeja, a webview fica invisível para o Chromium, com alvo de memória baixo. Com a janela aberta mas sem foco há 1 minuto, o alvo de memória também baixa, e volta ao normal assim que a janela recebe foco. Isso não acontece durante uma chamada nem enquanto algum áudio toca. O app não usa suspensão, para não perder mensagens e chamadas.
- **Enxugada depois de abrir:** 30 s depois de abrir, o app pede uma vez ao Chromium para liberar o que só a carga inicial usou.
- **Preferências em um arquivo JSON**, gravado de forma atômica (arquivo temporário + rename) e revalidado no Rust.

## Qualidade

- 42 testes automatizados em Rust: regras de origem, permissões, preferências, lista de contas (Voltar, conta repetida), script da página embutido, resumo das notas de atualização, hash de senha, espera após erros e alvo de memória.
- **CI no GitHub Actions** a cada push: `cargo fmt --check`, `clippy -D warnings`, testes e checagem de sintaxe dos scripts injetados.
- **Release** pelo workflow manual *Release*. Ele compila, gera o pacote do atualizador com a chave privada do projeto e publica o instalador e o `latest.json`. O campo opcional *notes* vira o resumo mostrado no aviso de atualização. Precisa dos secrets `TAURI_SIGNING_PRIVATE_KEY` e `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

## Compilar a partir do código

Requisitos: [Rust](https://rustup.rs) (stable), [Node.js](https://nodejs.org) 18+ e as *Build Tools* do Visual Studio (C++).

```powershell
git clone https://github.com/JonasaAugusto/wppcleanoptmized.git
cd wppcleanoptmized
npm install
npm run dev      # roda em modo de desenvolvimento
npm run build    # gera o instalador em src-tauri/target/release/bundle/nsis/
npm test         # testes do Rust
# pacote do atualizador: defina TAURI_SIGNING_PRIVATE_KEY com o caminho da chave
```

## Privacidade e segurança

- O app só carrega `https://web.whatsapp.com`. Qualquer outro endereço abre no navegador.
- Cada conta fica no seu próprio perfil do WebView2; uma não enxerga a sessão da outra. Remover uma conta pede confirmação numa caixa do Windows, fora da página (só a conta nova que nunca leu o QR code sai pelo **Voltar** sem perguntar).
- Câmera, microfone e notificações são liberados apenas para o WhatsApp.
- Não há telemetria. O app não lê nem envia o conteúdo das suas conversas. O desfoque e o tema são só CSS aplicado na tela.

---

Projeto pessoal, sem relação com o WhatsApp ou a Meta. "WhatsApp" e o logotipo são marcas registradas da Meta Platforms, Inc.
