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
//! A página só pede (adicionar, trocar, remover); quem decide é o host, e
//! remover uma conta pede confirmação numa caixa do Windows, fora da página.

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
                photo: String::new(),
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

    /// O que a página de uma conta recebe para desenhar as fotos na barra.
    pub fn for_page(&self, own: &str, unread: &HashMap<String, u32>) -> serde_json::Value {
        let list: Vec<_> = self
            .list
            .iter()
            .enumerate()
            .map(|(i, a)| {
                json!({
                    "id": a.id,
                    "n": i + 1,
                    "photo": a.photo,
                    "unread": unread.get(&a.id).copied().unwrap_or(0),
                })
            })
            .collect();
        json!({ "wl": "accounts", "self": own, "list": list })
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

    fn page_message(&self, own: &str) -> serde_json::Value {
        let unread = self.unread.lock().map(|u| u.clone()).unwrap_or_default();
        self.get().for_page(own, &unread)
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
    state.update(|a| a.active = id.to_string());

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

/// Conta nova: perfil novo, QR code na frente.
pub fn add(app: &AppHandle) {
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let id = id_from_bytes(&lock::random_bytes::<16>());
    app.state::<State>().update(|a| {
        a.list.push(Account {
            id: id.clone(),
            photo: String::new(),
        })
    });
    switch_to(app, &id);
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
            changed = account.photo != photo;
            account.photo = photo.to_string();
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
            photo: String::new(),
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
                },
                extra(A),
                extra("invalida"),
                Account {
                    id: B.into(),
                    photo: "javascript:alert(1)".into(),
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
        assert!(accounts.list[2].photo.is_empty());
        assert_eq!(accounts.active, MAIN_ID);
        // Conta ainda na lista não pode ter o perfil apagado.
        assert_eq!(accounts.pending_removal, ["c".repeat(32)]);
        assert_eq!(accounts.number(B), Some(3));
        assert_eq!(Accounts::default().sanitized(), Accounts::default());
    }

    #[test]
    fn mensagem_para_a_pagina() {
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), extra(A)],
            active: A.into(),
            pending_removal: Vec::new(),
        };
        let unread = HashMap::from([(A.to_string(), 4)]);
        let page = accounts.for_page(MAIN_ID, &unread);
        assert_eq!(page["wl"], "accounts");
        assert_eq!(page["self"], MAIN_ID);
        assert_eq!(page["list"][0]["unread"], 0);
        assert_eq!(page["list"][1]["id"], A);
        assert_eq!(page["list"][1]["n"], 2);
        assert_eq!(page["list"][1]["unread"], 4);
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
