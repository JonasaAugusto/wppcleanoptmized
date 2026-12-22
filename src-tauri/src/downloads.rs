//! Downloads: o host segura cada download e pergunta onde salvar num pop-up
//! dentro da página da conta (o mesmo mecanismo de perguntas de `prompt`).
//!
//! O WhatsApp Web baixa mídia e documentos criando um `blob:` e clicando num
//! link com `download`; o WebView2 entrega isso no evento DownloadStarting.
//! O handler marca o evento como tratado (a lista padrão de downloads do
//! WebView2 nunca aparece), segura o download com um deferral e pergunta:
//! "Salvar em Downloads" (direto na pasta padrão, sem Explorador), "Salvar
//! como…" (a caixa do Windows) ou "Abrir" (salva na pasta padrão e abre ao
//! terminar). Esc ou fechar cancela o download.
//!
//! A página nunca escolhe caminho: ela só devolve a escolha para o id que o
//! host gerou. Nome (saneado), pasta e colisões ("nome (1).ext") são
//! decididos aqui. Um script da página consegue responder o pop-up, então o
//! que pode acontecer sem o usuário fica limitado: "Abrir" só existe para os
//! tipos da lista branca (`download_name::can_open`: fotos, vídeo, áudio,
//! PDF, texto, Office sem macro; programas e scripts nunca abrem) e nunca
//! fica lembrado, e "Não perguntar de novo" só lembra as formas de salvar.
//! "Abrir" (no pop-up ou no aviso final), "Mostrar na pasta" e os botões da
//! seção Downloads das Configurações também pedem atividade recente com a
//! janela na frente (`prompt::user_acted`, que não prova clique), e repetir
//! rápido não abre de novo.
//!
//! "Não perguntar de novo" vale também para os downloads que já estavam na
//! fila (álbum, vários documentos): eles seguem a mesma escolha sem pop-up.
//! Com "Salvar como…" a preferência só é gravada quando o Explorador
//! devolve um caminho, e as caixas "Salvar como" abrem uma de cada vez,
//! começando na última pasta usada nelas (o Windows lembra; na primeira vez,
//! a pasta padrão).
//!
//! Janelas secundárias do próprio WhatsApp (`create_popup`) também passam por
//! aqui: o pop-up e o progresso aparecem na janela da conta que as abriu.
//!
//! Objetos COM do WebView2 (argumentos do evento, deferral, operação) só são
//! tocados na thread da interface: ficam num `thread_local!` dela, e quem
//! responde de outra thread chega por `run_on_main_thread` levando só o id.
//! O deferral nunca fica pendurado: app bloqueado ou janela da conta fechada
//! cancelam o download, e a pergunta tem prazo (`QUESTION_TTL_MS`). Trocar de
//! conta ou esconder a janela não cancela: a pergunta fica na página daquela
//! conta e aparece quando ela voltar para a frente (sem roubar o foco de
//! quem está usando outra conta).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, Manager, WebviewWindow, Wry};
use webview2_com::{
    take_pwstr, BytesReceivedChangedEventHandler, DownloadStartingEventHandler,
    IsDefaultDownloadDialogOpenChangedEventHandler, Microsoft::Web::WebView2::Win32::*,
    StateChangedEventHandler,
};
use windows_core::{Interface, BOOL, PCWSTR, PWSTR};

use crate::download_name as names;
use crate::{bridge, lock, native, prompt, settings};

const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// Concluídos lembrados para "Abrir" e "Mostrar na pasta" do aviso final.
const MAX_DONE: usize = 100;
/// Interrompido que dá para retomar: sem "Tentar de novo" até aqui, sai.
const STALE_AFTER: Duration = Duration::from_secs(10 * 60);
/// O mesmo pedido da página (abrir, mostrar na pasta) não se repete antes.
const REPEAT_AFTER: Duration = Duration::from_millis(1_500);

/// Parte compartilhada entre threads (só dados, nenhum objeto COM).
#[derive(Default)]
pub struct Shared(Mutex<SharedInner>);

#[derive(Default)]
struct SharedInner {
    /// Caminhos escolhidos para downloads em andamento.
    reserved: HashSet<PathBuf>,
    done: VecDeque<(String, Done)>,
    /// Caixa "Salvar como" aberta: id do download -> caixa.
    dialogs: HashMap<String, Arc<native::Dialog>>,
    /// Último pedido de cada tipo da página ("open:<id>", "pick").
    last_request: HashMap<String, Instant>,
}

struct Done {
    label: String,
    path: PathBuf,
}

impl Shared {
    fn with<T>(&self, f: impl FnOnce(&mut SharedInner) -> T) -> T {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut inner)
    }
}

thread_local! {
    /// Só na thread da interface.
    static LOCAL: RefCell<Local> = RefCell::default();
}

#[derive(Default)]
struct Local {
    waiting: HashMap<String, Waiting>,
    running: HashMap<String, Running>,
    /// "Salvar como" aberta agora (uma de cada vez) e as que esperam a vez.
    save_as_open: Option<String>,
    save_as_queue: VecDeque<String>,
}

/// Download segurado, esperando a escolha.
struct Waiting {
    /// Janela da conta: pop-up, progresso e dona das caixas.
    label: String,
    /// Janela onde o download nasceu (a da conta ou uma secundária dela).
    source: String,
    args: ICoreWebView2DownloadStartingEventArgs,
    deferral: ICoreWebView2Deferral,
    op: ICoreWebView2DownloadOperation,
    name: String,
    size: Option<u64>,
    /// "Salvar como…" lembrado: sem pop-up, então cancelar a caixa cancela.
    direct: bool,
    /// "Salvar como…" com "Não perguntar de novo": grava a preferência só se
    /// o Explorador devolver um caminho.
    remember_save_as: bool,
    /// Pergunta aberta na página para este download.
    question: Option<String>,
}

/// Download liberado, gravando no caminho escolhido.
struct Running {
    label: String,
    source: String,
    op: ICoreWebView2DownloadOperation,
    name: String,
    reserved: PathBuf,
    open: bool,
    state_token: i64,
    bytes_token: i64,
    last: Option<Instant>,
    /// Interrompido (dá para retomar) desde quando.
    interrupted: Option<Instant>,
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn owner_of(app: &AppHandle, label: &str) -> Option<isize> {
    app.get_webview_window(label)
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
}

fn post(app: &AppHandle, label: &str, message: serde_json::Value) {
    if let Some(window) = app.get_webview_window(label) {
        bridge::post_to(&window, message);
    }
}

fn locked(app: &AppHandle) -> bool {
    app.state::<lock::LockState>().is_locked()
}

// ------------------------------------------------------------------ pasta

/// Pasta padrão: a escolhida nas Configurações (se ainda existir) ou a
/// Downloads do Windows.
fn download_dir(app: &AppHandle, fallback: Option<&Path>) -> PathBuf {
    let folder = app.state::<settings::Store>().get().downloads.folder;
    if !folder.is_empty() && Path::new(&folder).is_dir() {
        return PathBuf::from(folder);
    }
    native::downloads_folder()
        .or_else(|| fallback.map(Path::to_path_buf))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Downloads")
        })
}

/// Caminho livre na pasta padrão, já reservado.
fn reserve_free(app: &AppHandle, name: &str, fallback: Option<&Path>) -> PathBuf {
    let dir = download_dir(app, fallback);
    app.state::<Shared>().with(|s| {
        let path = names::unique_path(&dir, name, |p| p.exists(), &s.reserved);
        s.reserved.insert(path.clone());
        path
    })
}

fn release(app: &AppHandle, path: &Path) {
    app.state::<Shared>().with(|s| s.reserved.remove(path));
}

// ------------------------------------------------------------------ evento

/// Deve ser chamado logo após criar a janela de uma conta, na thread principal.
pub fn attach(window: &WebviewWindow<Wry>) -> tauri::Result<()> {
    attach_for(window, window.label())
}

/// Janela secundária do WhatsApp: os downloads dela perguntam na janela da
/// conta `host` (a secundária não tem o script do app). Na thread principal.
pub fn attach_popup(window: &WebviewWindow<Wry>, host: &str) -> tauri::Result<()> {
    attach_for(window, host)
}

fn attach_for(window: &WebviewWindow<Wry>, host: &str) -> tauri::Result<()> {
    let app = window.app_handle().clone();
    let source = window.label().to_string();
    let label = host.to_string();
    window.with_webview(move |platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        if let Err(error) = unsafe { register(&platform.controller(), app, label, source) } {
            eprintln!("falha ao registrar o handler de downloads: {error}");
        }
    })
}

unsafe fn register(
    controller: &ICoreWebView2Controller,
    app: AppHandle,
    label: String,
    source: String,
) -> windows_core::Result<()> {
    unsafe {
        let webview = controller.CoreWebView2()?;
        // Runtime antigo sem a interface: fica o download padrão do WebView2.
        let Ok(webview4) = webview.cast::<ICoreWebView2_4>() else {
            return Ok(());
        };
        let mut token = 0i64;
        webview4.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                starting(&app, &label, &source, args)
            })),
            &mut token,
        )?;
        // Ctrl+J abriria a lista padrão de downloads: fecha na hora.
        if let Ok(webview9) = webview.cast::<ICoreWebView2_9>() {
            webview9.add_IsDefaultDownloadDialogOpenChanged(
                &IsDefaultDownloadDialogOpenChangedEventHandler::create(Box::new(|sender, _| {
                    let Some(sender) = sender.and_then(|s| s.cast::<ICoreWebView2_9>().ok()) else {
                        return Ok(());
                    };
                    let mut open = BOOL(0);
                    sender.IsDefaultDownloadDialogOpen(&mut open)?;
                    if open.as_bool() {
                        sender.CloseDefaultDownloadDialog()?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
    }
    Ok(())
}

unsafe fn starting(
    app: &AppHandle,
    label: &str,
    source: &str,
    args: ICoreWebView2DownloadStartingEventArgs,
) -> windows_core::Result<()> {
    unsafe {
        // Primeiro de tudo: a interface padrão nunca aparece, mesmo se algo
        // falhar depois.
        args.SetHandled(true)?;
        if locked(app) {
            return args.SetCancel(true);
        }
        let op = args.DownloadOperation()?;
        let mut suggested = PWSTR::null();
        args.ResultFilePath(&mut suggested)?;
        let suggested = take_pwstr(suggested);
        let name = names::sanitize_file_name(&suggested);
        let mut total = 0i64;
        let _ = op.TotalBytesToReceive(&mut total);
        let size = u64::try_from(total).ok().filter(|t| *t > 0);
        let prefs = app.state::<settings::Store>().get().downloads;
        let token = prompt::new_id();
        let fallback = Path::new(&suggested).parent();

        // Sem perguntar e sem Explorador: o caminho sai agora, sem deferral.
        if !prefs.ask && prefs.action != "saveAs" {
            let path = reserve_free(app, &name, fallback);
            let wide = wide_path(&path);
            if let Err(error) = args.SetResultFilePath(PCWSTR(wide.as_ptr())) {
                release(app, &path);
                return Err(error);
            }
            // "Abrir" nunca é lembrado: sem pergunta, só salva.
            track(app, label, source, &token, op, &name, path, false);
            return Ok(());
        }

        let deferral = args.GetDeferral()?;
        let direct = !prefs.ask;
        LOCAL.with(|l| {
            l.borrow_mut().waiting.insert(
                token.clone(),
                Waiting {
                    label: label.to_string(),
                    source: source.to_string(),
                    args,
                    deferral,
                    op,
                    name,
                    size,
                    direct,
                    remember_save_as: false,
                    question: None,
                },
            )
        });
        if direct {
            save_as(app, &token);
        } else {
            ask(app, &token);
        }
    }
    Ok(())
}

/// Pop-up na página da conta. Na thread da interface.
fn ask(app: &AppHandle, token: &str) {
    let Some((label, name, size)) = LOCAL.with(|l| {
        l.borrow()
            .waiting
            .get(token)
            .map(|w| (w.label.clone(), w.name.clone(), w.size))
    }) else {
        return;
    };
    let chosen = app.state::<settings::Store>().get().downloads.folder;
    let missing = !chosen.is_empty() && !Path::new(&chosen).is_dir();
    let folder = names::folder_name(&download_dir(app, None).to_string_lossy());
    let question = names::question(&name, size, &folder, missing);
    let handle = app.clone();
    let key = token.to_string();
    let id = prompt::ask(
        app,
        &label,
        question,
        Box::new(move |_, outcome| {
            let app = handle.clone();
            let _ = handle.run_on_main_thread(move || resolve(&app, &key, outcome));
        }),
    );
    LOCAL.with(|l| {
        if let Some(w) = l.borrow_mut().waiting.get_mut(token) {
            w.question = Some(id);
        }
    });
}

/// Resposta do pop-up (ou cancelamento). Na thread da interface.
fn resolve(app: &AppHandle, token: &str, outcome: prompt::Outcome) {
    let Some(mut waiting) = LOCAL.with(|l| l.borrow_mut().waiting.remove(token)) else {
        return;
    };
    if locked(app) {
        return cancel_waiting(waiting);
    }
    let choice = outcome.choice.as_str();
    match choice {
        "save" | "open" => {
            // "Abrir" só desta vez, só da lista branca e com atividade
            // recente na janela; senão salva e o aviso final oferece "Abrir".
            let open = choice == "open"
                && names::can_open(&waiting.name)
                && prompt::user_acted(app, &waiting.label);
            let path = reserve_free(app, &waiting.name, None);
            complete(app, token, waiting, path, open);
            if outcome.remember && choice == "save" {
                remember(app, choice);
            }
        }
        "saveAs" => {
            // Lembrado só se o Explorador devolver um caminho (save_as_done).
            waiting.remember_save_as = outcome.remember;
            LOCAL.with(|l| l.borrow_mut().waiting.insert(token.to_string(), waiting));
            save_as(app, token);
        }
        _ => cancel_waiting(waiting),
    }
}

/// "Não perguntar de novo": vale para todas as contas, e para os downloads
/// que já esperam resposta (seguem a mesma escolha, sem pop-up).
fn remember(app: &AppHandle, action: &str) {
    app.state::<settings::Store>()
        .update(|current| current.remember_download(action));
    bridge::broadcast_settings(app);
    prompt::settle_downloads(app, action);
}

fn complete(app: &AppHandle, token: &str, waiting: Waiting, path: PathBuf, open: bool) {
    let wide = wide_path(&path);
    // SAFETY: objetos COM na thread da interface, onde foram criados.
    let ok = unsafe { waiting.args.SetResultFilePath(PCWSTR(wide.as_ptr())) }.is_ok();
    let _ = unsafe { waiting.deferral.Complete() };
    if ok {
        track(
            app,
            &waiting.label,
            &waiting.source,
            token,
            waiting.op,
            &waiting.name,
            path,
            open,
        );
    } else {
        release(app, &path);
        post(
            app,
            &waiting.label,
            json!({ "wl": "download", "id": token, "state": "failed", "name": waiting.name,
                    "message": "Não foi possível gravar nessa pasta.", "canRetry": false }),
        );
    }
}

fn cancel_waiting(waiting: Waiting) {
    // SAFETY: objetos COM na thread da interface. Janela já destruída: as
    // chamadas falham e são ignoradas.
    unsafe {
        let _ = waiting.args.SetCancel(true);
        let _ = waiting.deferral.Complete();
    }
}

// ------------------------------------------------------------ salvar como

/// Caixa "Salvar como" para o download: uma de cada vez (vários downloads
/// com "Salvar como…" lembrado não empilham Exploradores). Na thread da
/// interface.
fn save_as(app: &AppHandle, token: &str) {
    let busy = LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        if l.save_as_open.is_some() {
            l.save_as_queue.push_back(token.to_string());
            true
        } else {
            l.save_as_open = Some(token.to_string());
            false
        }
    });
    if !busy {
        open_save_as(app, token);
    }
}

/// A caixa da vez fechou: abre a próxima que ainda espera.
fn next_save_as(app: &AppHandle) {
    let next = LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        l.save_as_open = None;
        while let Some(token) = l.save_as_queue.pop_front() {
            if l.waiting.contains_key(&token) {
                l.save_as_open = Some(token.clone());
                return Some(token);
            }
        }
        None
    });
    if let Some(token) = next {
        open_save_as(app, &token);
    }
}

/// Abre a caixa "Salvar como" numa thread própria, dona = janela da conta.
fn open_save_as(app: &AppHandle, token: &str) {
    let Some((label, name)) = LOCAL.with(|l| {
        l.borrow()
            .waiting
            .get(token)
            .map(|w| (w.label.clone(), w.name.clone()))
    }) else {
        return next_save_as(app);
    };
    let owner = owner_of(app, &label);
    let folder = download_dir(app, None);
    let handle = app.clone();
    let token = token.to_string();
    native::spawn_sta(move || {
        let shared = handle.state::<Shared>();
        let dialog = native::Dialog::current();
        shared.with(|s| s.dialogs.insert(token.clone(), Arc::clone(&dialog)));
        // Cancelado entre o pedido e esta thread: nem abre.
        let chosen = if locked(&handle) {
            None
        } else {
            native::save_as(owner.and_then(native::visible_owner), &folder, &name)
        };
        dialog.finished();
        shared.with(|s| s.dialogs.remove(&token));
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || save_as_done(&app, &token, chosen));
    });
}

fn save_as_done(app: &AppHandle, token: &str, chosen: Option<PathBuf>) {
    let slot = LOCAL.with(|l| l.borrow().save_as_open.as_deref() == Some(token));
    // Cancelado enquanto a caixa estava aberta (bloqueio, janela fechada).
    if let Some(waiting) = LOCAL.with(|l| l.borrow_mut().waiting.remove(token)) {
        save_as_result(app, token, waiting, chosen);
    }
    if slot {
        next_save_as(app);
    }
}

fn save_as_result(app: &AppHandle, token: &str, waiting: Waiting, chosen: Option<PathBuf>) {
    if locked(app) {
        return cancel_waiting(waiting);
    }
    match chosen {
        Some(path) => {
            let remember_it = waiting.remember_save_as;
            app.state::<Shared>()
                .with(|s| s.reserved.insert(path.clone()));
            complete(app, token, waiting, path, false);
            if remember_it {
                remember(app, "saveAs");
            }
        }
        // Desistiu do Explorador: volta ao pop-up (lá, Esc cancela), sem
        // gravar "Não perguntar de novo". Com "Salvar como…" lembrado não
        // há pop-up, e o download é cancelado.
        None if waiting.direct => cancel_waiting(waiting),
        None => {
            let mut waiting = waiting;
            waiting.remember_save_as = false;
            LOCAL.with(|l| l.borrow_mut().waiting.insert(token.to_string(), waiting));
            ask(app, token);
        }
    }
}

// --------------------------------------------------------------- progresso

#[allow(clippy::too_many_arguments)]
fn track(
    app: &AppHandle,
    label: &str,
    source: &str,
    token: &str,
    op: ICoreWebView2DownloadOperation,
    name: &str,
    path: PathBuf,
    open: bool,
) {
    let (mut state_token, mut bytes_token) = (0i64, 0i64);
    let (bytes_app, bytes_id) = (app.clone(), token.to_string());
    let (state_app, state_id) = (app.clone(), token.to_string());
    // SAFETY: operação COM na thread da interface.
    unsafe {
        let _ = op.add_BytesReceivedChanged(
            &BytesReceivedChangedEventHandler::create(Box::new(move |_, _| {
                progress(&bytes_app, &bytes_id, false);
                Ok(())
            })),
            &mut bytes_token,
        );
        let _ = op.add_StateChanged(
            &StateChangedEventHandler::create(Box::new(move |_, _| {
                state_changed(&state_app, &state_id);
                Ok(())
            })),
            &mut state_token,
        );
    }
    let shown = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    LOCAL.with(|l| {
        l.borrow_mut().running.insert(
            token.to_string(),
            Running {
                label: label.to_string(),
                source: source.to_string(),
                op,
                name: shown,
                reserved: path,
                open,
                state_token,
                bytes_token,
                last: None,
                interrupted: None,
            },
        )
    });
    progress(app, token, true);
}

fn progress(app: &AppHandle, token: &str, force: bool) {
    let message = LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        let r = l.running.get_mut(token)?;
        if !force && r.last.is_some_and(|t| t.elapsed() < PROGRESS_EVERY) {
            return None;
        }
        r.last = Some(Instant::now());
        let (mut got, mut total) = (0i64, 0i64);
        // SAFETY: operação COM na thread da interface.
        unsafe {
            let _ = r.op.BytesReceived(&mut got);
            let _ = r.op.TotalBytesToReceive(&mut total);
        }
        let percent = (total > 0).then(|| (got.max(0) * 100 / total).min(100));
        Some((
            r.label.clone(),
            json!({ "wl": "download", "id": token, "state": "progress", "name": r.name, "percent": percent }),
        ))
    });
    if let Some((label, message)) = message {
        post(app, &label, message);
    }
}

fn unregister(r: &Running) {
    // SAFETY: operação COM na thread da interface.
    unsafe {
        let _ = r.op.remove_StateChanged(r.state_token);
        let _ = r.op.remove_BytesReceivedChanged(r.bytes_token);
    }
}

fn interrupt_message(reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON) -> &'static str {
    match reason {
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE => "Não há espaço no disco.",
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_ACCESS_DENIED => {
            "Sem permissão para gravar nessa pasta."
        }
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NAME_TOO_LONG => {
            "O nome ou a pasta é longo demais."
        }
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TOO_LARGE => {
            "O arquivo é grande demais para essa pasta."
        }
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_BLOCKED_BY_POLICY
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_MALICIOUS
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_SECURITY_CHECK_FAILED => {
            "O Windows bloqueou este arquivo."
        }
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_DISCONNECTED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_TIMEOUT
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_SERVER_DOWN => "A conexão caiu.",
        _ => "Não foi possível baixar.",
    }
}

fn state_changed(app: &AppHandle, token: &str) {
    let Some((state, reason, can_resume)) = LOCAL.with(|l| {
        let l = l.borrow();
        let r = l.running.get(token)?;
        let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
        let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
        let mut can_resume = BOOL(0);
        // SAFETY: operação COM na thread da interface.
        unsafe {
            r.op.State(&mut state).ok()?;
            let _ = r.op.InterruptReason(&mut reason);
            let _ = r.op.CanResume(&mut can_resume);
        }
        Some((state, reason, can_resume.as_bool()))
    }) else {
        return;
    };
    match state {
        COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED => finished(app, token),
        COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED => {
            let keep = can_resume && reason != COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED;
            let Some((label, name)) = LOCAL.with(|l| {
                let mut l = l.borrow_mut();
                if keep {
                    l.running.get_mut(token).map(|r| {
                        r.interrupted = Some(Instant::now());
                        (r.label.clone(), r.name.clone())
                    })
                } else {
                    let r = l.running.remove(token)?;
                    unregister(&r);
                    release(app, &r.reserved);
                    Some((r.label, r.name))
                }
            }) else {
                return;
            };
            let message = if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED {
                json!({ "wl": "download", "id": token, "state": "canceled" })
            } else {
                json!({ "wl": "download", "id": token, "state": "failed", "name": name,
                        "message": interrupt_message(reason), "canRetry": keep })
            };
            post(app, &label, message);
            if keep {
                discard_later(app, token);
            }
        }
        // Retomado depois de "Tentar de novo".
        _ => {
            LOCAL.with(|l| {
                if let Some(r) = l.borrow_mut().running.get_mut(token) {
                    r.interrupted = None;
                }
            });
            progress(app, token, true);
        }
    }
}

/// Interrompido sem "Tentar de novo" por `STALE_AFTER`: solta o nome
/// reservado e os handlers, e o cartão passa a orientar baixar de novo.
fn discard_later(app: &AppHandle, token: &str) {
    let (handle, token) = (app.clone(), token.to_string());
    std::thread::spawn(move || {
        std::thread::sleep(STALE_AFTER);
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            let Some(r) = LOCAL.with(|l| {
                let mut l = l.borrow_mut();
                let stale = l
                    .running
                    .get(&token)?
                    .interrupted
                    .is_some_and(|at| at.elapsed() >= STALE_AFTER);
                if stale {
                    l.running.remove(&token)
                } else {
                    None
                }
            }) else {
                return;
            };
            unregister(&r);
            release(&app, &r.reserved);
            post(
                &app,
                &r.label,
                json!({ "wl": "download", "id": token, "state": "failed", "name": r.name,
                        "message": "O download ficou parado tempo demais.", "canRetry": false }),
            );
        });
    });
}

fn finished(app: &AppHandle, token: &str) {
    let Some(r) = LOCAL.with(|l| l.borrow_mut().running.remove(token)) else {
        return;
    };
    unregister(&r);
    release(app, &r.reserved);
    let mut final_path = PWSTR::null();
    // SAFETY: operação COM na thread da interface.
    let path = match unsafe { r.op.ResultFilePath(&mut final_path) } {
        Ok(()) => PathBuf::from(take_pwstr(final_path)),
        Err(_) => r.reserved.clone(),
    };
    let path = if path.as_os_str().is_empty() {
        r.reserved.clone()
    } else {
        path
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or(r.name);
    let folder = path
        .parent()
        .map(|p| names::folder_name(&p.to_string_lossy()))
        .unwrap_or_default();
    let openable = names::can_open(&name);
    app.state::<Shared>().with(|s| {
        s.done.push_back((
            token.to_string(),
            Done {
                label: r.label.clone(),
                path: path.clone(),
            },
        ));
        while s.done.len() > MAX_DONE {
            s.done.pop_front();
        }
    });
    post(
        app,
        &r.label,
        json!({ "wl": "download", "id": token, "state": "done", "name": name,
                "folder": folder, "canOpen": openable }),
    );
    // Bloqueado: não abre nada por cima da tela de senha; o aviso com
    // "Abrir" fica na página para depois.
    if r.open && openable && !locked(app) {
        let owner = owner_of(app, &r.label);
        native::spawn_sta(move || {
            native::open_file(owner.and_then(native::visible_owner), &path);
        });
    }
}

// ----------------------------------------------------- pedidos da página

fn done_path(app: &AppHandle, label: &str, token: &str) -> Option<PathBuf> {
    app.state::<Shared>().with(|s| {
        s.done
            .iter()
            .find(|(id, d)| id == token && d.label == label)
            .map(|(_, d)| d.path.clone())
    })
}

/// Pedido da página que age fora dela: só com atividade recente na janela
/// da frente (`prompt::user_acted`, que não prova clique), com o app
/// desbloqueado, e não de novo logo em seguida.
fn allowed(app: &AppHandle, label: &str, key: &str) -> bool {
    if locked(app) || !prompt::user_acted(app, label) {
        return false;
    }
    let key = format!("{label}:{key}");
    app.state::<Shared>().with(|s| {
        let now = Instant::now();
        s.last_request.retain(|_, at| at.elapsed() < REPEAT_AFTER);
        if s.last_request.contains_key(&key) {
            return false;
        }
        s.last_request.insert(key, now);
        true
    })
}

/// "Abrir" no aviso de concluído. Só arquivos baixados nesta janela, só os
/// tipos da lista branca, e nunca com o app bloqueado.
pub fn open(app: &AppHandle, label: &str, token: &str) {
    let Some(path) = done_path(app, label, token) else {
        return;
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !names::can_open(&name) || !path.is_file() || !allowed(app, label, &format!("open:{token}"))
    {
        return;
    }
    let owner = owner_of(app, label);
    native::spawn_sta(move || {
        native::open_file(owner.and_then(native::visible_owner), &path);
    });
}

/// "Mostrar na pasta": Explorador com o arquivo selecionado.
pub fn show(app: &AppHandle, label: &str, token: &str) {
    let Some(path) = done_path(app, label, token) else {
        return;
    };
    if !allowed(app, label, &format!("show:{token}")) {
        return;
    }
    native::spawn_sta(move || {
        if !native::show_in_folder(&path) {
            if let Some(dir) = path.parent() {
                native::open_file(None, dir);
            }
        }
    });
}

/// "Tentar de novo" num download interrompido que pode ser retomado.
/// Chamado na thread da interface (mensagem da página).
pub fn retry(app: &AppHandle, label: &str, token: &str) {
    if locked(app) {
        return;
    }
    // Fora do empréstimo: retomar pode disparar o StateChanged na hora.
    let op = LOCAL.with(|l| {
        l.borrow()
            .running
            .get(token)
            .filter(|r| r.label == label)
            .map(|r| r.op.clone())
    });
    if let Some(op) = op {
        // SAFETY: operação COM na thread da interface.
        let _ = unsafe { op.Resume() };
    }
}

/// "Alterar…" nas Configurações: seletor de pasta do Windows.
pub fn pick_folder(app: &AppHandle, label: &str) {
    if !allowed(app, label, "pick") {
        return;
    }
    let owner = owner_of(app, label);
    let start = download_dir(app, None);
    let handle = app.clone();
    native::spawn_sta(move || {
        let Some(folder) = native::pick_folder(owner.and_then(native::visible_owner), &start)
        else {
            return;
        };
        let folder = folder.to_string_lossy().into_owned();
        handle
            .state::<settings::Store>()
            .update(|current| Some(current.with_download_folder(&folder)));
        bridge::broadcast_settings(&handle);
    });
}

/// "Restaurar": volta para a Downloads do Windows.
pub fn reset_folder(app: &AppHandle, label: &str) {
    if !allowed(app, label, "reset") {
        return;
    }
    app.state::<settings::Store>()
        .update(|current| Some(current.with_download_folder("")));
    bridge::broadcast_settings(app);
}

// ------------------------------------------------------------ cancelamento

/// Cancela os downloads esperando resposta (de uma janela ou de todas),
/// fechando a caixa "Salvar como" que estiver aberta. Os que já estão
/// gravando continuam. Na thread da interface.
fn cancel_waiting_where(app: &AppHandle, label: Option<&str>) {
    let gone: Vec<(String, Waiting)> = LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        let ids: Vec<String> = l
            .waiting
            .iter()
            .filter(|(_, w)| label.is_none_or(|label| w.label == label || w.source == label))
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| l.waiting.remove(&id).map(|w| (id, w)))
            .collect()
    });
    for (id, waiting) in gone {
        if let Some(dialog) = app.state::<Shared>().with(|s| s.dialogs.remove(&id)) {
            dialog.close();
        }
        // Janela secundária fechada: o pop-up na janela da conta sai junto.
        if let Some(question) = &waiting.question {
            prompt::dismiss(app, question);
        }
        cancel_waiting(waiting);
    }
}

/// App bloqueado: nenhum download espera resposta. De qualquer thread.
pub fn lock_all(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || cancel_waiting_where(&handle, None));
}

/// A janela da conta foi destruída. Na thread da interface.
pub fn window_gone(app: &AppHandle, label: &str) {
    cancel_waiting_where(app, Some(label));
    let gone: Vec<Running> = LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        let ids: Vec<String> = l
            .running
            .iter()
            .filter(|(_, r)| r.label == label || r.source == label)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| l.running.remove(&id))
            .collect()
    });
    for r in gone {
        unregister(&r);
        release(app, &r.reserved);
    }
    app.state::<Shared>()
        .with(|s| s.done.retain(|(_, d)| d.label != label));
}
