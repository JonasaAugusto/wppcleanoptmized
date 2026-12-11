//! Atualização automática pelas releases do GitHub (tauri-plugin-updater).
//!
//! O app confere `latest.json` da última release ao abrir e quando pedido. O
//! instalador baixado só é aceito com assinatura válida da chave pública em
//! `tauri.conf.json`, então nem a página nem o servidor conseguem instalar
//! outra coisa. A página só mostra o aviso e pede para instalar.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;
use tauri::{menu::MenuItem, AppHandle, Manager, Wry};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::bridge;

#[derive(Default)]
pub struct Pending(Mutex<Option<Update>>);

/// Item "Verificar atualizações" da bandeja, para trocar o texto.
pub struct TrayItem(pub MenuItem<Wry>);

fn notify(app: &AppHandle, state: &str, version: Option<&str>) {
    bridge::post_to_page(
        app,
        json!({ "wl": "update", "state": state, "version": version }),
    );
}

pub fn check(app: &AppHandle, manual: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = match app.updater() {
            Ok(updater) => updater.check().await,
            Err(error) => Err(error),
        };
        match result {
            Ok(Some(update)) => {
                let version = update.version.clone();
                if let Some(item) = app.try_state::<TrayItem>() {
                    let _ = item.0.set_text(format!("Instalar atualização {version}"));
                }
                if let Ok(mut pending) = app.state::<Pending>().0.lock() {
                    *pending = Some(update);
                }
                notify(&app, "available", Some(&version));
            }
            Ok(None) => {
                if manual {
                    notify(&app, "none", None);
                }
            }
            Err(error) => {
                eprintln!("falha ao verificar atualizações: {error}");
                if manual {
                    notify(&app, "error", None);
                }
            }
        }
    });
}

/// Instala a atualização pendente; sem nenhuma, verifica de novo.
pub fn install(app: &AppHandle) {
    let Some(update) = app
        .state::<Pending>()
        .0
        .lock()
        .ok()
        .and_then(|mut p| p.take())
    else {
        check(app, true);
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        notify(&app, "installing", Some(&update.version));
        // No Windows o instalador fecha o app sozinho; o restart é o plano B.
        match update.download_and_install(|_, _| {}, || {}).await {
            Ok(()) => app.restart(),
            Err(error) => {
                eprintln!("falha ao instalar a atualização: {error}");
                notify(&app, "error", None);
            }
        }
    });
}

/// Primeira verificação alguns segundos depois de abrir, sem atrasar o início.
pub fn check_later(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        check(&app, false);
    });
}
