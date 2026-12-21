//! Várias contas do WhatsApp no mesmo app, sem limite.
//!
//! Cada conta tem a sua janela e o seu perfil do WebView2. A conta principal
//! usa o perfil padrão, então quem já usava o app continua logado. Cada conta
//! extra recebe um identificador aleatório de 16 bytes, que o Tauri usa como
//! perfil nomeado do WebView2 (`EBWebView/WV2Profile_<hex>`): cookies,
//! IndexedDB, localStorage, cache e service worker ficam separados, e uma conta
//! não enxerga a sessão da outra. Perfis da mesma pasta de dados dividem o
//! processo do navegador, o da GPU e o de rede, então uma conta extra custa
//! basicamente o processo da página dela (e o do service worker), não um
//! navegador inteiro, como custaria uma pasta de dados própria para cada uma.
//!
//! Só a conta em foco fica visível. As outras ficam escondidas e com o alvo de
//! memória baixo (o mesmo modo da bandeja), mas rodando: mensagens,
//! notificações e chamadas continuam chegando em todas. Suspender as outras
//! (TrySuspend) pararia os timers da página e as notificações.
//!
//! A página só pede (adicionar, trocar, remover, voltar); quem decide é o
//! host, e remover uma conta pede confirmação numa caixa do Windows, fora da
//! página. A exceção é o "Voltar" da tela do QR code de uma conta que acabou
//! de ser adicionada e nunca foi vinculada: ela sai sem perguntar, porque não
//! há sessão nenhuma a perder (veja `go_back`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use webview2_com::{take_pwstr, Microsoft::Web::WebView2::Win32::*};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND,
    MB_TOPMOST, MB_YESNO, MESSAGEBOX_STYLE,
};
use windows_core::{Interface, PCWSTR, PWSTR};

use crate::{bridge, lock, memory, origin, settings};

/// Conta principal: perfil padrão do WebView2 e janela `main`.
pub const MAIN_ID: &str = "main";
const LABEL_PREFIX: &str = "conta-";
/// Ao abrir o app, as contas extras sobem uma de cada vez, sem pico de CPU.
const STAGGER: Duration = Duration::from_secs(3);
const MAX_PHOTO_LEN: usize = 2048;
/// Tentativas de apagar o perfil de uma conta removida. O WebView2 solta os
/// arquivos pouco depois de a janela fechar; o que sobrar fica para a próxima
/// vez que o app abrir.
const REMOVE_TRIES: u32 = 5;
const REMOVE_WAIT: Duration = Duration::from_secs(3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    /// `main` ou 32 dígitos hexadecimais (o perfil do WebView2).
    pub id: String,
    /// Foto de perfil informada pela página da própria conta.
    pub photo: String,
    /// Adicionada pelo "+ WhatsApp" e ainda não vinculada (o QR code nunca foi
    /// lido). Só uma conta assim sai pelo "Voltar" sem confirmação. Contas
    /// gravadas antes da 1.3.1 não têm o campo e ficam `false`.
    pub fresh: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Accounts {
    /// Sempre começa pela principal; as extras vêm na ordem em que entraram.
    pub list: Vec<Account>,
    /// Conta em foco, que volta a ser a da frente quando o app abre.
    pub active: String,
    /// Perfis de contas removidas que ainda não puderam ser apagados.
    pub pending_removal: Vec<String>,
}

impl Default for Accounts {
    fn default() -> Self {
        Self {
            list: vec![Account {
                id: MAIN_ID.into(),
                ..Account::default()
            }],
            active: MAIN_ID.into(),
            pending_removal: Vec::new(),
        }
    }
}

pub fn is_extra_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn id_from_bytes(bytes: &[u8; 16]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Rótulo da janela de uma conta.
pub fn label_for(id: &str) -> String {
    if id == MAIN_ID {
        crate::MAIN_WINDOW.to_string()
    } else {
        format!("{LABEL_PREFIX}{id}")
    }
}

/// Conta dona de uma janela; `None` para janelas que não são de conta.
pub fn id_for_label(label: &str) -> Option<&str> {
    if label == crate::MAIN_WINDOW {
        return Some(MAIN_ID);
    }
    label
        .strip_prefix(LABEL_PREFIX)
        .filter(|id| is_extra_id(id))
}

/// Perfil do WebView2 da conta; a principal fica no perfil padrão.
pub fn profile_for(id: &str) -> Option<[u8; 16]> {
    if !is_extra_id(id) {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&id[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Só fotos servidas pelo próprio WhatsApp (`https://*.whatsapp.net`).
pub fn is_photo_url(value: &str) -> bool {
    value.len() <= MAX_PHOTO_LEN
        && url::Url::parse(value).is_ok_and(|url| {
            url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.port().is_none()
                && url
                    .host_str()
                    .is_some_and(|host| host.ends_with(".whatsapp.net"))
        })
}

impl Accounts {
    /// Principal primeiro e uma vez só, extras válidas e sem repetição.
    pub fn sanitized(mut self) -> Self {
        let mut list = Self::default().list;
        let mut main_seen = false;
        for mut account in std::mem::take(&mut self.list) {
            if !is_photo_url(&account.photo) {
                account.photo.clear();
            }
            // Conta que já mostrou a foto de perfil foi vinculada.
            if !account.photo.is_empty() {
                account.fresh = false;
            }
            if account.id == MAIN_ID {
                if !main_seen {
                    main_seen = true;
                    list[0].photo = account.photo;
                }
            } else if is_extra_id(&account.id) && !list.iter().any(|a| a.id == account.id) {
                list.push(account);
            }
        }
        self.list = list;
        if !self.contains(&self.active) {
            self.active = MAIN_ID.into();
        }
        let mut pending: Vec<String> = Vec::new();
        for id in std::mem::take(&mut self.pending_removal) {
            if is_extra_id(&id) && !self.contains(&id) && !pending.contains(&id) {
                pending.push(id);
            }
        }
        self.pending_removal = pending;
        self
    }

    pub fn contains(&self, id: &str) -> bool {
        self.list.iter().any(|a| a.id == id)
    }

    /// Número exibido ("Conta 2"): a posição na lista, a partir de 1.
    pub fn number(&self, id: &str) -> Option<usize> {
        self.list.iter().position(|a| a.id == id).map(|i| i + 1)
    }

    /// Conta que o "Voltar" pode apagar sem perguntar: extra (nunca a
    /// principal), ainda na lista e nunca vinculada.
    pub fn can_discard(&self, id: &str) -> bool {
        is_extra_id(id) && self.list.iter().any(|a| a.id == id && a.fresh)
    }

    /// Conta adicionada que ainda espera o QR code, se houver: só a última da
    /// lista (a mais recente). Uma conta nova mais antiga que tenha ficado com
    /// a marca por engano não é reaberta pelo "+ WhatsApp" para sempre.
    pub fn waiting_link(&self) -> Option<&str> {
        self.list
            .last()
            .filter(|a| a.fresh && is_extra_id(&a.id))
            .map(|a| a.id.as_str())
    }

    /// Para onde o "Voltar" da conta `own` leva: a conta de onde se veio, se
    /// ainda existir e já estiver vinculada; senão a principal. A principal
    /// não tem "Voltar" (`None`), nem uma conta que não está na lista.
    pub fn back_target(&self, own: &str, previous: Option<&str>) -> Option<String> {
        if own == MAIN_ID || !self.contains(own) {
            return None;
        }
        let came_from =
            previous.filter(|p| *p != own && self.list.iter().any(|a| a.id == *p && !a.fresh));
        Some(came_from.unwrap_or(MAIN_ID).to_string())
    }

    /// O que a página de uma conta recebe para desenhar as fotos na barra e,
    /// na tela do QR code, o "Voltar" (`back`: a conta para onde ele leva).
    pub fn for_page(
        &self,
        own: &str,
        unread: &HashMap<String, u32>,
        previous: Option<&str>,
    ) -> serde_json::Value {
        let list: Vec<_> = self
            .list
            .iter()
            .enumerate()
            .map(|(i, a)| {
                json!({
                    "id": a.id,
                    "n": i + 1,
                    "photo": a.photo,
                    "fresh": a.fresh,
                    "unread": unread.get(&a.id).copied().unwrap_or(0),
                })
            })
            .collect();
        let back = self.back_target(own, previous);
        json!({ "wl": "accounts", "self": own, "list": list, "back": back })
    }
}

// ------------------------------------------------------------------ estado

pub struct State {
    path: Option<PathBuf>,
    data: Mutex<Accounts>,
    unread: Mutex<HashMap<String, u32>>,
    /// Criação de janelas em série: o mesmo rótulo não pode nascer duas vezes.
    creating: Mutex<()>,
    /// Modo apresentação: vale para todas as contas, só nesta sessão.
    presenting: AtomicBool,
    /// Conta que estava na frente antes da atual: destino do "Voltar".
    previous: Mutex<Option<String>>,
}

impl State {
    pub fn load(path: Option<PathBuf>) -> Self {
        let data = path.as_deref().map(read_file).unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
            unread: Mutex::default(),
            creating: Mutex::default(),
            presenting: AtomicBool::new(false),
            previous: Mutex::default(),
        }
    }

    pub fn get(&self) -> Accounts {
        self.data.lock().map(|d| d.clone()).unwrap_or_default()
    }

    pub fn active(&self) -> String {
        self.data
            .lock()
            .map(|d| d.active.clone())
            .unwrap_or_else(|_| MAIN_ID.into())
    }

    /// Altera a lista e grava em disco se algo mudou.
    pub fn update(&self, change: impl FnOnce(&mut Accounts)) {
        let Ok(mut current) = self.data.lock() else {
            return;
        };
        let mut next = current.clone();
        change(&mut next);
        let next = next.sanitized();
        if next == *current {
            return;
        }
        *current = next;
        if let Some(path) = &self.path {
            if let Err(error) = settings::write_file(path, &*current) {
                eprintln!("falha ao salvar as contas: {error}");
            }
        }
    }

    /// Guarda a contagem de não lidas de uma conta. Verdadeiro se mudou.
    pub fn set_unread(&self, id: &str, count: u32) -> bool {
        let Ok(mut unread) = self.unread.lock() else {
            return false;
        };
        unread.insert(id.to_string(), count) != Some(count)
    }

    pub fn forget_unread(&self, id: &str) {
        if let Ok(mut unread) = self.unread.lock() {
            unread.remove(id);
        }
    }

    /// Não lidas somando todas as contas (bandeja e barra de tarefas).
    pub fn total_unread(&self) -> u32 {
        self.unread
            .lock()
            .map(|u| u.values().fold(0u32, |sum, n| sum.saturating_add(*n)))
            .unwrap_or(0)
    }

    pub fn presenting(&self) -> bool {
        self.presenting.load(Ordering::SeqCst)
    }

    pub fn set_presenting(&self, on: bool) {
        self.presenting.store(on, Ordering::SeqCst);
    }

    fn previous(&self) -> Option<String> {
        self.previous.lock().ok().and_then(|p| p.clone())
    }

    /// Torna `id` a conta da frente, lembrando de onde se veio.
    fn set_active(&self, id: &str) {
        let before = self.active();
        if before != id {
            if let Ok(mut previous) = self.previous.lock() {
                *previous = Some(before);
            }
        }
        self.update(|a| a.active = id.to_string());
    }

    /// Tira da lista a conta nunca vinculada, numa única alteração: se ela
    /// acabou de ser vinculada (ou não pode ser descartada por outro motivo),
    /// nada muda. O perfil vai para a fila de apagar. Verdadeiro se saiu.
    fn discard_unlinked(&self, id: &str) -> bool {
        let mut discarded = false;
        self.update(|a| {
            if a.can_discard(id) {
                a.list.retain(|account| account.id != id);
                a.pending_removal.push(id.to_string());
                discarded = true;
            }
        });
        discarded
    }

    fn page_message(&self, own: &str) -> serde_json::Value {
        let unread = self.unread.lock().map(|u| u.clone()).unwrap_or_default();
        self.get()
            .for_page(own, &unread, self.previous().as_deref())
    }
}

fn read_file(path: &Path) -> Accounts {
    let Ok(text) = fs::read_to_string(path) else {
        return Accounts::default();
    };
    match serde_json::from_str::<Accounts>(&text) {
        Ok(accounts) => accounts.sanitized(),
        Err(error) => {
            eprintln!("lista de contas corrompida ({error}); só a principal fica");
            let _ = fs::rename(path, path.with_extension("json.bad"));
            Accounts::default()
        }
    }
}

// ----------------------------------------------------------------- janelas

pub fn window<R: Runtime>(app: &AppHandle<R>, id: &str) -> Option<WebviewWindow<R>> {
    app.get_webview_window(&label_for(id))
}

/// Janela da conta em foco.
pub fn active_window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    window(app, &app.state::<State>().active())
}

/// Janelas de todas as contas abertas.
pub fn windows<R: Runtime>(app: &AppHandle<R>) -> Vec<WebviewWindow<R>> {
    app.webview_windows()
        .into_values()
        .filter(|w| id_for_label(w.label()).is_some())
        .collect()
}

/// Janela da conta, criada escondida se ainda não existir. Não chamar da
/// thread principal com o app rodando (a webview nasceria em branco).
fn ensure_window(app: &AppHandle, id: &str) -> Option<WebviewWindow> {
    let state = app.state::<State>();
    let _creating = state.creating.lock().ok()?;
    if let Some(window) = window(app, id) {
        return Some(window);
    }
    match crate::create_account_window(app, id, false) {
        Ok(window) => Some(window),
        Err(error) => {
            eprintln!("falha ao abrir a janela da conta: {error}");
            None
        }
    }
}

/// Abre as outras contas em segundo plano, uma de cada vez, e termina de
/// apagar perfis de contas removidas.
pub fn open_others_later(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        delete_pending_profiles(&app);
        for account in app.state::<State>().get().list {
            if window(&app, &account.id).is_some() {
                continue;
            }
            std::thread::sleep(STAGGER);
            if !app.state::<State>().get().contains(&account.id) {
                continue;
            }
            if let Some(window) = ensure_window(&app, &account.id) {
                if app.state::<State>().active() != account.id {
                    memory::park(&window);
                }
            }
        }
    });
}

/// Traz a conta para a frente no lugar da atual. Chamar fora da thread principal.
pub fn switch_to(app: &AppHandle, id: &str) {
    let state = app.state::<State>();
    if !state.get().contains(id) {
        return;
    }
    if app.state::<lock::LockState>().is_locked() {
        crate::show_main(app);
        return;
    }
    let Some(to) = ensure_window(app, id) else {
        return;
    };
    let from = active_window(app).filter(|w| w.label() != to.label());
    state.set_active(id);

    // A janela que entra assume a posição e o tamanho da que sai.
    let geometry = from.as_ref().and_then(|w| {
        let maximized = w.is_maximized().unwrap_or(false);
        Some((maximized, w.outer_position().ok()?, w.inner_size().ok()?))
    });
    let to_maximized = to.is_maximized().unwrap_or(false);
    if let Some((false, position, size)) = geometry {
        if !to_maximized {
            let _ = to.set_position(position);
            let _ = to.set_size(size);
        }
    }
    let _ = to.set_zoom(app.state::<settings::Store>().get().zoom);
    crate::show_main(app);
    match geometry {
        Some((true, ..)) => {
            let _ = to.maximize();
        }
        Some((false, position, size)) if to_maximized => {
            let _ = to.unmaximize();
            let _ = to.set_position(position);
            let _ = to.set_size(size);
        }
        _ => {}
    }
    if let Some(from) = from {
        let _ = from.hide();
        memory::park(&from);
    }
    broadcast(app);
}

/// Conta nova: perfil novo, QR code na frente. Se já há uma conta adicionada
/// esperando o QR code, ela volta para a frente em vez de nascer outra (perfis
/// abandonados no QR code não se acumulam).
pub fn add(app: &AppHandle) {
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let state = app.state::<State>();
    let waiting = state.get().waiting_link().map(str::to_string);
    let id = waiting.unwrap_or_else(|| {
        let id = id_from_bytes(&lock::random_bytes::<16>());
        state.update(|a| {
            a.list.push(Account {
                id: id.clone(),
                photo: String::new(),
                fresh: true,
            })
        });
        id
    });
    switch_to(app, &id);
}

/// "Voltar" na tela do QR code da conta `own` (a da janela que pediu, nunca
/// um id vindo da página). Leva de volta à conta anterior. Se `own` foi
/// adicionada e nunca vinculada, ela sai: janela fechada, fora da lista e o
/// perfil apagado em seguida (ou na próxima abertura, se o WebView2 ainda o
/// prender). A principal e contas já vinculadas nunca são apagadas aqui.
pub fn go_back(app: &AppHandle, own: &str) {
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let state = app.state::<State>();
    let Some(target) = state.get().back_target(own, state.previous().as_deref()) else {
        return;
    };
    if state.active() == own {
        switch_to(app, &target);
        // A troca não aconteceu (app bloqueado no meio do caminho, janela do
        // destino que não abriu): a janela visível fica, nada é apagado e o
        // botão da página volta a responder sozinho.
        if state.active() == own {
            return;
        }
    }
    // "Nunca vinculada" é conferido no mesmo passo que a tira da lista, para
    // não apagar uma conta que a página já deu como vinculada. Não cobre um
    // QR code lido no último instante, antes de a lista de conversas aparecer:
    // aí a sessão neste computador é apagada e o celular pode continuar
    // listando este aparelho até ser desconectado por lá.
    if state.discard_unlinked(own) {
        forget(app, own);
        delete_pending_profiles(app);
    }
}

/// A página da conta mostrou a barra de ícones ou a lista de conversas: o QR
/// code foi lido e ela deixa de ser descartável pelo "Voltar".
pub fn mark_linked(app: &AppHandle, label: &str) {
    let Some(id) = id_for_label(label) else {
        return;
    };
    let mut changed = false;
    app.state::<State>().update(|a| {
        if let Some(account) = a.list.iter_mut().find(|a| a.id == id && a.fresh) {
            account.fresh = false;
            changed = true;
        }
    });
    if changed {
        broadcast(app);
    }
}

/// Remove uma conta extra deste computador, com confirmação do Windows.
pub fn remove(app: &AppHandle, id: &str) {
    let state = app.state::<State>();
    let accounts = state.get();
    let Some(number) = accounts.number(id).filter(|_| is_extra_id(id)) else {
        return;
    };
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let question = format!(
        "Remover a Conta {number} deste computador?\n\n\
         A sessão dela neste PC é apagada; as outras contas não mudam.\n\n\
         Para o celular também tirar este computador da lista de aparelhos \
         conectados, antes abra a conta e use ⋮ > Desconectar."
    );
    if !message_box(&question, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) {
        return;
    }
    if state.active() == id {
        switch_to(app, MAIN_ID);
    }
    forget(app, id);
    state.update(|a| a.pending_removal.push(id.to_string()));
    delete_pending_profiles(app);
}

/// Fecha a janela e tira a conta da lista (o perfil fica para depois).
fn forget(app: &AppHandle, id: &str) {
    if let Some(window) = window(app, id) {
        let _ = window.destroy();
    }
    let state = app.state::<State>();
    state.update(|a| a.list.retain(|account| account.id != id));
    state.forget_unread(id);
    crate::refresh_unread(app);
    broadcast(app);
}

/// Apaga em segundo plano os perfis de contas removidas.
fn delete_pending_profiles(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..REMOVE_TRIES {
            let pending = app.state::<State>().get().pending_removal;
            if pending.is_empty() {
                return;
            }
            std::thread::sleep(REMOVE_WAIT);
            for id in pending {
                let Some(profile) = profile_for(&id) else {
                    continue;
                };
                match tauri::async_runtime::block_on(app.remove_profile(profile)) {
                    Ok(()) => app
                        .state::<State>()
                        .update(|a| a.pending_removal.retain(|other| *other != id)),
                    Err(error) => eprintln!("perfil da conta removida ainda em uso: {error}"),
                }
            }
        }
    });
}

/// A página da conta mostrou a foto de perfil.
pub fn set_photo(app: &AppHandle, label: &str, photo: &str) {
    let Some(id) = id_for_label(label) else {
        return;
    };
    if !is_photo_url(photo) {
        return;
    }
    let mut changed = false;
    app.state::<State>().update(|a| {
        if let Some(account) = a.list.iter_mut().find(|account| account.id == id) {
            changed = account.photo != photo || account.fresh;
            account.photo = photo.to_string();
            account.fresh = false;
        }
    });
    if changed {
        broadcast(app);
    }
}

/// Manda a lista de contas a uma janela.
pub fn post_list<R: Runtime>(window: &WebviewWindow<R>) {
    if let Some(id) = id_for_label(window.label()) {
        let message = window.state::<State>().page_message(id);
        bridge::post_to(window, message);
    }
}

/// Manda a lista de contas a todas as janelas, cada uma sabendo qual é ela.
pub fn broadcast<R: Runtime>(app: &AppHandle<R>) {
    for window in windows(app) {
        post_list(&window);
    }
}

// ---------------------------------------------------------- isolamento

/// Conta extra: a janela nasce em `about:blank` e só vai ao WhatsApp depois
/// de confirmar que a webview está mesmo no perfil da conta. WebView2 Runtime
/// antigo (anterior ao 101) ignora o perfil e abriria a sessão da principal.
pub fn open_when_isolated(window: &WebviewWindow, id: &str) -> tauri::Result<()> {
    let expected = id.to_string();
    let target = window.clone();
    window.with_webview(move |platform| {
        let controller = platform.controller();
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            match profile_name(&controller) {
                Ok(name) if name.eq_ignore_ascii_case(&expected) => {
                    let url: Vec<u16> =
                        origin::WHATSAPP_URL.encode_utf16().chain(Some(0)).collect();
                    controller
                        .CoreWebView2()
                        .and_then(|webview| webview.Navigate(PCWSTR(url.as_ptr())))
                }
                _ => {
                    let app = target.app_handle().clone();
                    std::thread::spawn(move || isolation_failed(&app, &expected));
                    Ok(())
                }
            }
        };
        if let Err(error) = result {
            eprintln!("falha ao abrir a conta: {error}");
        }
    })
}

unsafe fn profile_name(controller: &ICoreWebView2Controller) -> windows_core::Result<String> {
    unsafe {
        let webview = controller.CoreWebView2()?.cast::<ICoreWebView2_13>()?;
        let mut name = PWSTR::null();
        webview.Profile()?.ProfileName(&mut name)?;
        Ok(take_pwstr(name))
    }
}

fn isolation_failed(app: &AppHandle, id: &str) {
    eprintln!("perfil separado indisponível; conta extra cancelada");
    if app.state::<State>().active() == id {
        switch_to(app, MAIN_ID);
    }
    // Nenhum perfil novo foi criado: só a janela e a entrada na lista saem.
    forget(app, id);
    message_box(
        "Não foi possível abrir outra conta: o Microsoft Edge WebView2 Runtime \
         deste computador é antigo demais para separar as sessões.\n\n\
         Atualize o Windows (ou o WebView2 Runtime) e tente de novo.",
        MB_OK | MB_ICONINFORMATION,
    );
}

/// Caixa de mensagem do Windows, fora da página. Verdadeiro se a resposta for Sim.
fn message_box(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide(crate::APP_NAME));
    // SAFETY: os dois buffers terminam em zero e vivem até o fim da chamada.
    let answer = unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            style | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    answer == IDYES
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0123456789abcdef0123456789abcdef";
    const B: &str = "fedcba9876543210fedcba9876543210";

    fn extra(id: &str) -> Account {
        Account {
            id: id.into(),
            ..Account::default()
        }
    }

    fn fresh(id: &str) -> Account {
        Account {
            fresh: true,
            ..extra(id)
        }
    }

    #[test]
    fn rotulos_e_perfis() {
        assert_eq!(label_for(MAIN_ID), crate::MAIN_WINDOW);
        assert_eq!(id_for_label(crate::MAIN_WINDOW), Some(MAIN_ID));
        assert_eq!(id_for_label(&label_for(A)), Some(A));
        assert_eq!(id_for_label("lock"), None);
        assert_eq!(id_for_label("popup-1"), None);
        assert_eq!(id_for_label("conta-xyz"), None);
        // A principal fica no perfil padrão; a extra, no perfil do próprio id.
        assert_eq!(profile_for(MAIN_ID), None);
        let profile = profile_for(A).unwrap();
        assert_eq!(id_from_bytes(&profile), A);
        assert!(!is_extra_id(&A.to_uppercase()));
        assert!(!is_extra_id(&A[1..]));
        assert!(profile_for("+123456789abcdef0123456789abcdef").is_none());
    }

    #[test]
    fn so_fotos_do_whatsapp() {
        assert!(is_photo_url(
            "https://pps.whatsapp.net/v/t61.24694-24/1_n.jpg?ccb=11-4&oh=01&oe=6"
        ));
        for url in [
            "",
            "http://pps.whatsapp.net/a.jpg",
            "https://pps.whatsapp.net.evil.example/a.jpg",
            "https://evil.example/?u=pps.whatsapp.net",
            "https://user@pps.whatsapp.net/a.jpg",
            "https://pps.whatsapp.net:8443/a.jpg",
            "blob:https://web.whatsapp.com/abc",
            "data:image/png;base64,AAAA",
        ] {
            assert!(!is_photo_url(url), "deveria recusar {url:?}");
        }
        let long = format!("https://pps.whatsapp.net/{}", "a".repeat(MAX_PHOTO_LEN));
        assert!(!is_photo_url(&long));
    }

    #[test]
    fn lista_e_corrigida() {
        let accounts = Accounts {
            list: vec![
                extra(A),
                Account {
                    id: MAIN_ID.into(),
                    photo: "https://pps.whatsapp.net/p.jpg".into(),
                    fresh: true,
                },
                extra(A),
                extra("invalida"),
                Account {
                    id: B.into(),
                    photo: "javascript:alert(1)".into(),
                    fresh: true,
                },
                extra(MAIN_ID),
            ],
            active: "sumiu".into(),
            pending_removal: vec![A.into(), "x".into(), "c".repeat(32), "c".repeat(32)],
        }
        .sanitized();
        let ids: Vec<_> = accounts.list.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, [MAIN_ID, A, B]);
        assert_eq!(accounts.list[0].photo, "https://pps.whatsapp.net/p.jpg");
        // A principal nunca é "nova", mesmo que o arquivo diga o contrário.
        assert!(!accounts.list[0].fresh);
        assert!(accounts.list[2].photo.is_empty());
        assert!(accounts.list[2].fresh);
        assert_eq!(accounts.active, MAIN_ID);
        // Conta ainda na lista não pode ter o perfil apagado.
        assert_eq!(accounts.pending_removal, ["c".repeat(32)]);
        assert_eq!(accounts.number(B), Some(3));
        assert_eq!(Accounts::default().sanitized(), Accounts::default());
    }

    #[test]
    fn mensagem_para_a_pagina() {
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), fresh(A)],
            active: A.into(),
            pending_removal: Vec::new(),
        };
        let unread = HashMap::from([(A.to_string(), 4)]);
        let page = accounts.for_page(MAIN_ID, &unread, None);
        assert_eq!(page["wl"], "accounts");
        assert_eq!(page["self"], MAIN_ID);
        assert_eq!(page["list"][0]["unread"], 0);
        assert_eq!(page["list"][0]["fresh"], false);
        assert_eq!(page["list"][1]["id"], A);
        assert_eq!(page["list"][1]["n"], 2);
        assert_eq!(page["list"][1]["unread"], 4);
        assert_eq!(page["list"][1]["fresh"], true);
        // A principal não tem "Voltar"; a conta nova volta para a principal.
        assert!(page["back"].is_null());
        assert_eq!(accounts.for_page(A, &unread, None)["back"], MAIN_ID);
    }

    #[test]
    fn so_conta_nova_nunca_vinculada_e_descartavel() {
        let accounts = Accounts {
            list: vec![fresh(MAIN_ID), extra(A), fresh(B)],
            active: B.into(),
            pending_removal: Vec::new(),
        };
        // Mesmo marcada (arquivo adulterado), a principal nunca é descartável.
        assert!(!accounts.can_discard(MAIN_ID));
        assert!(!accounts.can_discard(A), "conta já vinculada");
        assert!(accounts.can_discard(B));
        assert!(
            !accounts.can_discard(&"c".repeat(32)),
            "conta fora da lista"
        );
        assert!(!accounts.can_discard(""));
        assert_eq!(accounts.waiting_link(), Some(B));

        // O "+ WhatsApp" só reabre a conta nova se ela for a última da lista:
        // uma marca esquecida numa conta mais antiga não trava novas contas.
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), fresh(A), extra(B)],
            ..Accounts::default()
        };
        assert!(accounts.can_discard(A));
        assert_eq!(accounts.waiting_link(), None);
        let accounts = Accounts {
            list: vec![fresh(MAIN_ID)],
            ..Accounts::default()
        };
        assert_eq!(accounts.waiting_link(), None, "a principal nunca espera QR");

        // Mostrou a foto de perfil: foi vinculada.
        let mut with_photo = fresh(B);
        with_photo.photo = "https://pps.whatsapp.net/b.jpg".into();
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), with_photo],
            ..Accounts::default()
        }
        .sanitized();
        assert!(!accounts.can_discard(B));
        assert_eq!(accounts.waiting_link(), None);
    }

    #[test]
    fn voltar_tira_so_a_conta_nova() {
        let state = State::load(None);
        state.update(|a| {
            a.list.push(extra(A));
            a.list.push(fresh(B));
        });
        assert!(!state.discard_unlinked(MAIN_ID));
        assert!(!state.discard_unlinked(A));
        assert_eq!(state.get().list.len(), 3);
        assert!(state.get().pending_removal.is_empty());

        assert!(state.discard_unlinked(B));
        let after = state.get();
        let ids: Vec<_> = after.list.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, [MAIN_ID, A]);
        // O perfil fica na fila para apagar (agora ou na próxima abertura).
        assert_eq!(after.pending_removal, [B]);
        assert!(!state.discard_unlinked(B), "só uma vez");

        // Vinculada um instante antes do "Voltar": nada sai.
        state.update(|a| a.list.push(fresh(&"c".repeat(32))));
        state.update(|a| a.list[2].fresh = false);
        assert!(!state.discard_unlinked(&"c".repeat(32)));
        assert_eq!(state.get().list.len(), 3);
    }

    #[test]
    fn voltar_leva_a_conta_anterior() {
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), extra(A), fresh(B)],
            active: B.into(),
            pending_removal: Vec::new(),
        };
        assert_eq!(accounts.back_target(B, Some(A)).as_deref(), Some(A));
        assert_eq!(
            accounts.back_target(B, Some(MAIN_ID)).as_deref(),
            Some(MAIN_ID)
        );
        // Sem origem, origem sumida ou a própria: a principal.
        assert_eq!(accounts.back_target(B, None).as_deref(), Some(MAIN_ID));
        let gone = "c".repeat(32);
        assert_eq!(
            accounts.back_target(B, Some(&gone)).as_deref(),
            Some(MAIN_ID)
        );
        assert_eq!(accounts.back_target(B, Some(B)).as_deref(), Some(MAIN_ID));
        // Conta vinculada que caiu no QR code volta para a conta de onde veio.
        assert_eq!(
            accounts.back_target(A, Some(MAIN_ID)).as_deref(),
            Some(MAIN_ID)
        );
        assert_eq!(accounts.back_target(A, Some(B)).as_deref(), Some(MAIN_ID));
        // Principal e conta fora da lista: sem "Voltar".
        assert_eq!(accounts.back_target(MAIN_ID, Some(A)), None);
        assert_eq!(accounts.back_target(&gone, Some(A)), None);
        assert_eq!(Accounts::default().back_target(MAIN_ID, None), None);

        let state = State::load(None);
        state.update(|a| a.list.push(extra(A)));
        state.set_active(A);
        state.set_active(A);
        assert_eq!(state.previous().as_deref(), Some(MAIN_ID));
        state.set_active(MAIN_ID);
        assert_eq!(state.previous().as_deref(), Some(A));
    }

    #[test]
    fn arquivo_antigo_sem_marca_de_conta_nova() {
        let old =
            format!(r#"{{"list":[{{"id":"main"}},{{"id":"{A}","photo":""}}],"active":"{A}"}}"#);
        let accounts: Accounts = serde_json::from_str(&old).unwrap();
        let accounts = accounts.sanitized();
        assert!(
            !accounts.can_discard(A),
            "conta da 1.3.0 nunca é apagada pelo Voltar"
        );
        let text = serde_json::to_string(&Accounts {
            list: vec![extra(MAIN_ID), fresh(A)],
            ..Accounts::default()
        })
        .unwrap();
        let back: Accounts = serde_json::from_str(&text).unwrap();
        assert!(back.can_discard(A));
    }

    #[test]
    fn grava_e_le_de_volta() {
        let dir = std::env::temp_dir().join(format!("wl-accounts-{}", std::process::id()));
        let path = dir.join("accounts.json");
        let state = State::load(Some(path.clone()));
        state.update(|a| {
            a.list.push(extra(A));
            a.active = A.into();
        });
        let again = State::load(Some(path.clone())).get();
        assert_eq!(again.list.len(), 2);
        assert_eq!(again.active, A);

        fs::write(&path, "{quebrado").unwrap();
        assert_eq!(State::load(Some(path.clone())).get(), Accounts::default());
        assert!(path.with_extension("json.bad").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn nao_lidas_somam_todas_as_contas() {
        let state = State::load(None);
        assert!(state.set_unread(MAIN_ID, 3));
        assert!(!state.set_unread(MAIN_ID, 3));
        assert!(state.set_unread(A, u32::MAX));
        assert_eq!(state.total_unread(), u32::MAX);
        state.forget_unread(A);
        assert_eq!(state.total_unread(), 3);
    }
}
