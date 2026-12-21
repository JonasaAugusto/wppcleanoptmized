//! "Sincronizar", no menu ⋮ da lista de conversas: recarrega o WhatsApp Web
//! de uma conta de forma limpa, sem sair dela.
//!
//! O histórico vem do celular e dos servidores do WhatsApp; o app não tem como
//! buscá-lo por conta própria. O que ele faz é um recarregamento limpo: a
//! página cancela o registro do service worker (para a versão atual do
//! WhatsApp Web ser instalada de novo), o host apaga só o cache HTTP do perfil
//! daquela conta e recarrega. A página volta, reconecta e recebe do celular o
//! que estiver faltando. Cookies, IndexedDB, localStorage e Cache Storage, onde
//! ficam a sessão e as mensagens, não são tocados: a conta continua conectada.
//! As outras contas não são recarregadas.

use std::collections::HashSet;
use std::sync::Mutex;

use serde_json::json;
use tauri::{AppHandle, Manager};
use webview2_com::{ClearBrowsingDataCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows_core::Interface;

use crate::bridge;

/// Janelas recarregadas pelo "Sincronizar", à espera de a página voltar.
#[derive(Default)]
pub struct Pending(Mutex<HashSet<String>>);

/// Recarrega a conta da janela `label`. Recusa com janela de chamada aberta,
/// que cairia junto.
pub fn start(app: &AppHandle, label: &str) {
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    let in_call = app
        .webview_windows()
        .keys()
        .any(|label| label.starts_with("popup-"));
    if in_call {
        bridge::post_to(&window, json!({ "wl": "sync", "state": "busy" }));
        return;
    }
    if let Ok(mut pending) = app.state::<Pending>().0.lock() {
        pending.insert(label.to_string());
    }
    let _ = window.with_webview(|platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            platform
                .controller()
                .CoreWebView2()
                .and_then(|webview| clear_cache_and_reload(&webview))
        };
        if let Err(error) = result {
            eprintln!("falha ao sincronizar: {error}");
        }
    });
}

/// Apaga o cache HTTP (só ele) do perfil desta webview e recarrega. Runtime
/// antigo, sem a limpeza por tipo, só recarrega.
unsafe fn clear_cache_and_reload(webview: &ICoreWebView2) -> windows_core::Result<()> {
    unsafe {
        let profile = webview
            .cast::<ICoreWebView2_13>()
            .and_then(|webview| webview.Profile())
            .and_then(|profile| profile.cast::<ICoreWebView2Profile2>());
        let Ok(profile) = profile else {
            return webview.Reload();
        };
        let target = webview.clone();
        // Recarrega mesmo se a limpeza falhar. O retorno chega na thread da
        // webview.
        let reload = ClearBrowsingDataCompletedHandler::create(Box::new(move |_| target.Reload()));
        profile.ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE, &reload)
    }
}

/// A página avisou que carregou: verdadeiro se veio de um "Sincronizar".
pub fn finished(app: &AppHandle, label: &str) -> bool {
    app.state::<Pending>()
        .0
        .lock()
        .map(|mut pending| pending.remove(label))
        .unwrap_or(false)
}
