//! Pop-ups do host dentro da página: a camada Tauri da máquina de perguntas
//! de `ask`. Um mecanismo só para tudo o que antes ia para uma caixa do
//! Windows (remover conta, conta repetida, falha de isolamento) e para o
//! "onde salvar" dos downloads.
//!
//! O pop-up usa o mesmo componente de diálogo do app na página (ui.js), com
//! o tema e a paleta escolhidos. A página recebe `{wl:"ask", id, ...}`,
//! confirma com `askShown` e devolve `answer` com a escolha; o host confere a
//! janela, o id (aleatório, de uso único) e a escolha antes de chamar quem
//! perguntou. O pop-up está ao alcance dos scripts da página, e o host não
//! tem como saber se foi uma pessoa quem respondeu: o que protege é o efeito
//! de cada escolha (veja `ask`). A caixa do Windows (em português, com os
//! mesmos botões) só aparece quando não há página visível e pronta para
//! mostrar o pop-up, ou quando a página não confirma a tempo; aí o pop-up da
//! página recebe `askClose`, e confirmação ou resposta atrasada da página
//! também é respondida com `askClose` (nunca reabre nada).
//!
//! Quem pergunta recebe a resposta numa função (`Callback`) chamada fora de
//! qualquer trava, na thread de quem resolveu; ela não pode demorar.
//! `ask_blocking` serve às threads de `accounts` que esperam a resposta.

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::ask::{self, Answered, Native, Post, Question, Resolved, Shown};
use crate::{accounts, bridge, lock, native};

const TICK: Duration = Duration::from_millis(250);
/// Janela de "atividade recente" de `user_acted`.
const RECENT_INPUT_MS: u64 = 2_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub choice: String,
    /// "Não perguntar de novo" marcado.
    pub remember: bool,
}

pub type Callback = Box<dyn FnOnce(&AppHandle, Outcome) + Send>;

pub struct State {
    epoch: Instant,
    inner: Mutex<Inner>,
}

struct Inner {
    questions: ask::Questions<Callback>,
    /// Thread do relógio rodando (prazos e falta de confirmação).
    ticking: bool,
    /// Caixa do Windows aberta: id da pergunta -> caixa.
    dialogs: HashMap<String, Arc<native::Dialog>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            inner: Mutex::new(Inner {
                questions: ask::Questions::default(),
                ticking: false,
                dialogs: HashMap::new(),
            }),
        }
    }
}

impl State {
    fn now(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn with<T>(&self, f: impl FnOnce(&mut Inner, u64) -> T) -> T {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut inner, now)
    }
}

/// Id aleatório de 128 bits (pergunta ou download).
pub fn new_id() -> String {
    accounts::id_from_bytes(&lock::random_bytes::<16>())
}

fn send(app: &AppHandle, posts: Vec<Post>) {
    for post in posts {
        if let Some(window) = app.get_webview_window(&post.label) {
            bridge::post_to(&window, post.message);
        }
    }
}

fn deliver(app: &AppHandle, resolved: Vec<Resolved<Callback>>) {
    for r in resolved {
        if cfg!(debug_assertions) {
            eprintln!("[pergunta] {}: {} {:?}", r.label, r.choice, r.cause);
        }
        // Resolvida por outro caminho com a caixa do Windows aberta: fecha.
        close_dialog(app, &r.id);
        (r.payload)(
            app,
            Outcome {
                choice: r.choice,
                remember: r.remember,
            },
        );
    }
}

fn close_dialog(app: &AppHandle, id: &str) {
    if let Some(dialog) = app
        .state::<State>()
        .with(|inner, _| inner.dialogs.remove(id))
    {
        dialog.close();
    }
}

fn hwnd_of(app: &AppHandle, label: &str) -> Option<isize> {
    app.get_webview_window(label)
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
}

/// Atividade recente na janela `label`, para os pedidos da página que agem
/// fora dela (abrir um arquivo baixado, mostrar na pasta, trocar a pasta
/// padrão): houve entrada no Windows há no máximo `RECENT_INPUT_MS` e a
/// janela está na frente. Não prova clique (o relógio de entrada do Windows
/// também conta movimento do mouse): só evita que a página aja com ninguém
/// diante do computador. O que limita o dano é o que cada pedido pode fazer.
pub fn user_acted(app: &AppHandle, label: &str) -> bool {
    let (age, foreground) = native::input_proof(hwnd_of(app, label));
    foreground && age.is_some_and(|age| age <= RECENT_INPUT_MS)
}

/// Pergunta na página da janela `label`, na fila dela. Se a página não a
/// mostrar a tempo, vai para a caixa do Windows. Devolve o id.
pub fn ask(app: &AppHandle, label: &str, question: Question, done: Callback) -> String {
    let id = new_id();
    let posts = app.state::<State>().with(|inner, now| {
        let posts = inner.questions.ask(&id, label, question, done, now);
        start_ticker(app, inner);
        posts
    });
    send(app, posts);
    id
}

/// Pergunta sobre contas: na janela `prefer` (a que pediu), senão na da
/// frente, senão em qualquer conta visível com a página pronta. Uma janela
/// escondida não serve (o aviso ficaria lá até o usuário voltar a ela): sem
/// nenhuma página visível e pronta, direto na caixa do Windows. Devolve o id
/// e a janela do pop-up (`None` = caixa do Windows).
pub fn ask_account(
    app: &AppHandle,
    prefer: Option<&str>,
    question: Question,
    done: Callback,
) -> (String, Option<String>) {
    let active = accounts::active_window(app).map(|w| w.label().to_string());
    let mut candidates: Vec<String> = prefer.map(str::to_string).into_iter().collect();
    candidates.extend(active.clone());
    candidates.extend(accounts::windows(app).iter().map(|w| w.label().to_string()));
    candidates.retain(|label| {
        app.get_webview_window(label)
            .is_some_and(|w| w.is_visible().unwrap_or(false))
    });
    let state = app.state::<State>();
    let target = state.with(|inner, _| {
        candidates
            .into_iter()
            .find(|label| inner.questions.is_ready(label))
    });
    match target {
        Some(label) => {
            let id = ask(app, &label, question, done);
            (id, Some(label))
        }
        None => {
            let id = new_id();
            let label = active.unwrap_or_else(|| crate::MAIN_WINDOW.to_string());
            let native = state
                .with(|inner, now| inner.questions.ask_native(&id, &label, question, done, now));
            show_native(app, native);
            (id, None)
        }
    }
}

/// `ask_account` esperando a resposta. Nunca chamar da thread da interface.
pub fn ask_blocking(app: &AppHandle, prefer: Option<&str>, question: Question) -> Outcome {
    let safe = question.safe.clone();
    let (tx, rx) = mpsc::channel();
    ask_account(
        app,
        prefer,
        question,
        Box::new(move |_, outcome| {
            let _ = tx.send(outcome);
        }),
    );
    rx.recv().unwrap_or(Outcome {
        choice: safe,
        remember: false,
    })
}

/// Aviso sem decisão (um botão só); ninguém espera a resposta.
pub fn notify(app: &AppHandle, question: Question) {
    ask_account(app, None, question, Box::new(|_, _| {}));
}

fn close_on_page(app: &AppHandle, label: &str, id: &str) {
    send(
        app,
        vec![Post {
            label: label.to_string(),
            message: serde_json::json!({ "wl": "askClose", "id": id }),
        }],
    );
}

/// `{wl:"answer"}` da página da janela `label`. Resposta recusada (pergunta
/// já resolvida, na caixa do Windows, de outra janela) fecha o pop-up que a
/// página ainda mostrar.
pub fn answer(app: &AppHandle, label: &str, id: &str, choice: &str, remember: bool) {
    let result = app
        .state::<State>()
        .with(|inner, now| inner.questions.answer(label, id, choice, remember, now));
    match result {
        Answered::Done(resolved, posts) => {
            send(app, posts);
            deliver(app, vec![resolved]);
        }
        Answered::Again(posts) => send(app, posts),
        Answered::Refused => close_on_page(app, label, id),
    }
}

/// `{wl:"askShown"}`: o pop-up está na tela. Se a pergunta já foi resolvida
/// ou foi para a caixa do Windows (página lenta), o pop-up atrasado fecha:
/// nunca as duas ao mesmo tempo, e nada é reaberto.
pub fn shown(app: &AppHandle, label: &str, id: &str) {
    let result = app
        .state::<State>()
        .with(|inner, now| inner.questions.shown(label, id, now));
    if result == Shown::No {
        close_on_page(app, label, id);
    }
}

/// "Não perguntar de novo" num pop-up de download (só "save" ou
/// "saveAs"): os outros downloads que esperam resposta (em qualquer janela)
/// seguem a mesma escolha, sem pop-up.
pub fn settle_downloads(app: &AppHandle, choice: &str) {
    let choice = choice.to_string();
    let (resolved, posts) = app.state::<State>().with(|inner, now| {
        inner.questions.settle(
            |q| (q.kind == "download" && q.can_remember(&choice)).then(|| choice.clone()),
            now,
        )
    });
    send(app, posts);
    deliver(app, resolved);
}

/// A janela foi escondida pela troca de conta: as perguntas de conta dela
/// passam a ter prazo (veja `ask::Question::hidden_ttl_ms`).
pub fn window_hidden(app: &AppHandle, label: &str) {
    app.state::<State>()
        .with(|inner, now| inner.questions.window_hidden(label, now));
}

/// A janela voltou para a frente: o prazo de escondida para.
pub fn window_shown(app: &AppHandle, label: &str) {
    app.state::<State>()
        .with(|inner, _| inner.questions.window_shown(label));
}

/// A página avisou "pronta" (carregou ou recarregou).
pub fn page_ready(app: &AppHandle, label: &str) {
    let posts = app
        .state::<State>()
        .with(|inner, now| inner.questions.page_ready(label, now));
    send(app, posts);
}

/// A janela começou a navegar: a página atual (e o pop-up nela) vai sumir.
pub fn page_gone(app: &AppHandle, label: &str) {
    app.state::<State>()
        .with(|inner, now| inner.questions.page_gone(label, now));
}

/// O host desiste de uma pergunta (vale a escolha segura; o pop-up fecha).
pub fn dismiss(app: &AppHandle, id: &str) {
    let result = app
        .state::<State>()
        .with(|inner, now| inner.questions.cancel(id, now));
    if let Some((resolved, posts)) = result {
        send(app, posts);
        deliver(app, vec![resolved]);
    }
}

/// A janela foi destruída: as perguntas dela valem a escolha segura.
pub fn window_gone(app: &AppHandle, label: &str) {
    let resolved = app
        .state::<State>()
        .with(|inner, _| inner.questions.window_gone(label));
    deliver(app, resolved);
}

/// App bloqueado: toda pergunta vale a escolha segura e some da tela.
pub fn cancel_all(app: &AppHandle) {
    let (resolved, posts) = app
        .state::<State>()
        .with(|inner, _| inner.questions.cancel_all());
    send(app, posts);
    deliver(app, resolved);
}

/// Relógio dos prazos: uma thread só enquanto houver pergunta pendente.
fn start_ticker(app: &AppHandle, inner: &mut Inner) {
    if inner.ticking {
        return;
    }
    inner.ticking = true;
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(TICK);
        let state = app.state::<State>();
        let (tick, stop) = state.with(|inner, now| {
            let tick = inner.questions.tick(now);
            let stop = inner.questions.is_empty();
            if stop {
                inner.ticking = false;
            }
            (tick, stop)
        });
        send(&app, tick.posts);
        deliver(&app, tick.resolved);
        for native in tick.native {
            show_native(&app, native);
        }
        if stop {
            break;
        }
    });
}

/// Caixa do Windows em português, com os botões da pergunta, numa thread
/// própria. Dona = a janela da pergunta (ou a da frente), se estiver visível.
fn show_native(app: &AppHandle, native: Native) {
    let owner = app
        .get_webview_window(&native.label)
        .or_else(|| accounts::active_window(app))
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize);
    let app = app.clone();
    native::spawn_sta(move || {
        let state = app.state::<State>();
        let id = native.id;
        let dialog = native::Dialog::current();
        // Já resolvida por outro caminho (bloqueio, prazo): não abre.
        let open = state.with(|inner, _| {
            inner.dialogs.insert(id.clone(), Arc::clone(&dialog));
            inner.questions.is_native(&id)
        });
        if !open {
            state.with(|inner, _| inner.dialogs.remove(&id));
            return;
        }
        let q = native.question;
        let labels: Vec<String> = q
            .buttons
            .iter()
            .map(|b| {
                if b.hint.is_empty() {
                    b.label.clone()
                } else {
                    format!("{}\n{}", b.label, b.hint)
                }
            })
            .collect();
        let default = q.buttons.iter().position(|b| b.id == q.focus).unwrap_or(0);
        let text = match &q.file {
            Some(file) if file.size.is_empty() => format!("{}\n\n{}", file.name, q.text),
            Some(file) => format!("{} · {}\n\n{}", file.name, file.size, q.text),
            None => q.text.clone(),
        };
        let (index, checked) = native::task_dialog(
            owner.and_then(native::visible_owner),
            q.kind == "warning",
            &q.title,
            text.trim_end(),
            &labels,
            default,
            q.check.as_deref(),
        );
        dialog.finished();
        let choice = index
            .and_then(|i| q.buttons.get(i))
            .map_or_else(|| q.safe.clone(), |b| b.id.clone());
        let result = state.with(|inner, now| {
            inner.dialogs.remove(&id);
            inner.questions.answer_native(&id, &choice, checked, now)
        });
        if let Some((resolved, posts)) = result {
            send(&app, posts);
            deliver(&app, vec![resolved]);
        }
    });
}
