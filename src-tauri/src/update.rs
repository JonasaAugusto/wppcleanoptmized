//! Atualização automática pelas releases do GitHub (tauri-plugin-updater).
//!
//! O app confere `latest.json` da última release 10 s depois de abrir, a cada
//! 12 horas e quando pedido. O instalador baixado só é aceito com assinatura
//! válida da chave pública em `tauri.conf.json`, então nem a página nem o
//! servidor conseguem instalar outra coisa. A página mostra o aviso "Nova
//! atualização disponível" e pede para instalar; o resto é daqui.
//!
//! Instalar: espera terminar qualquer chamada aberta, baixa mostrando o
//! progresso, guarda o estado das janelas e entrega ao instalador NSIS no modo
//! de `tauri.conf.json` (`passive`: só uma barra de progresso, sem perguntas).
//! O plugin fecha o app e o instalador o abre de novo já atualizado. Perfis,
//! sessões e preferências ficam na pasta de dados do usuário e não são tocados.
//! Se o download ou a verificação falhar, a página mostra o erro e o app segue
//! nesta versão.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;
use tauri::{menu::MenuItem, AppHandle, Manager, Wry};
use tauri_plugin_updater::{Update, UpdaterExt};
use tauri_plugin_window_state::AppHandleExt;

use crate::{accounts, bridge};

const FIRST_CHECK_AFTER: Duration = Duration::from_secs(10);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
const CALL_POLL: Duration = Duration::from_secs(3);
/// Tamanho do resumo das notas mostrado no aviso.
const NOTES_MAX_CHARS: usize = 280;
const NOTES_MAX_LINES: usize = 4;

#[derive(Default)]
pub struct Pending {
    update: Mutex<Option<Update>>,
    installing: AtomicBool,
    /// A última procura terminou sem versão nova: a página pode dizer
    /// "Atualizado" (sem isso ela só sabe a própria versão).
    up_to_date: AtomicBool,
}

/// Item "Verificar atualizações" da bandeja, para trocar o texto.
pub struct TrayItem(pub MenuItem<Wry>);

/// Resumo curto das notas da versão: primeiras linhas com texto, sem marcas
/// de Markdown no começo e sem a linha de download da página da release.
pub fn summary(notes: &str) -> String {
    let lines: Vec<&str> = notes
        .lines()
        .map(|line| line.trim().trim_start_matches(['#', '-', '*', '•', ' ']))
        .filter(|line| !line.is_empty() && !line.contains("Setup.exe"))
        .take(NOTES_MAX_LINES)
        .collect();
    let text = lines.join("\n");
    if text.chars().count() <= NOTES_MAX_CHARS {
        return text;
    }
    let cut: String = text.chars().take(NOTES_MAX_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Manda o estado da atualização a todas as contas. O aviso (`popup`) só
/// aparece na conta que está na frente.
fn notify(app: &AppHandle, state: &str, extra: serde_json::Value, popup: bool) {
    let active = accounts::label_for(&app.state::<accounts::State>().active());
    for window in accounts::windows(app) {
        let mut message = json!({ "wl": "update", "state": state });
        if let (Some(map), Some(more)) = (message.as_object_mut(), extra.as_object()) {
            map.extend(more.clone());
            map.insert("popup".into(), (popup && window.label() == active).into());
        }
        bridge::post_to(&window, message);
    }
}

fn available_message(update: &Update) -> serde_json::Value {
    json!({
        "version": update.version,
        "notes": update.body.as_deref().map(summary).unwrap_or_default(),
    })
}

/// Procura atualização. `manual`: o usuário pediu, então "nenhuma" e erros
/// também são avisados.
pub fn check(app: &AppHandle, manual: bool) {
    check_with(app, manual, true);
}

fn check_with(app: &AppHandle, manual: bool, popup: bool) {
    if app.state::<Pending>().installing.load(Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = match app.updater() {
            Ok(updater) => updater.check().await,
            Err(error) => Err(error),
        };
        match result {
            Ok(Some(update)) => {
                app.state::<Pending>()
                    .up_to_date
                    .store(false, Ordering::SeqCst);
                let version = update.version.clone();
                if let Some(item) = app.try_state::<TrayItem>() {
                    let _ = item.0.set_text(format!("Atualizar agora ({version})"));
                }
                let message = available_message(&update);
                if let Ok(mut pending) = app.state::<Pending>().update.lock() {
                    *pending = Some(update);
                }
                notify(&app, "available", message, popup);
            }
            Ok(None) => {
                app.state::<Pending>()
                    .up_to_date
                    .store(true, Ordering::SeqCst);
                // Sem pedido do usuário, a página só marca "Atualizado", sem
                // aviso. Pedido: o aviso sai na conta da frente (`popup`) e na
                // que pediu.
                notify(&app, "none", json!({ "quiet": !manual }), manual);
            }
            Err(error) => {
                eprintln!("falha ao verificar atualizações: {error}");
                if manual {
                    notify(&app, "checkError", json!({}), true);
                }
            }
        }
    });
}

/// A página (re)carregou: recebe o estado atual, sem abrir o aviso de novo.
pub fn post_state(app: &AppHandle, window: &tauri::WebviewWindow) {
    let pending = app.state::<Pending>();
    if pending.installing.load(Ordering::SeqCst) {
        bridge::post_to(window, json!({ "wl": "update", "state": "installing" }));
        return;
    }
    let message = pending
        .update
        .lock()
        .ok()
        .and_then(|p| p.as_ref().map(available_message));
    if let Some(mut message) = message {
        if let Some(map) = message.as_object_mut() {
            map.insert("wl".into(), "update".into());
            map.insert("state".into(), "available".into());
            map.insert("popup".into(), false.into());
        }
        bridge::post_to(window, message);
    } else if pending.up_to_date.load(Ordering::SeqCst) {
        bridge::post_to(
            window,
            json!({ "wl": "update", "state": "none", "quiet": true }),
        );
    }
}

fn in_call(app: &AppHandle) -> bool {
    app.webview_windows()
        .keys()
        .any(|label| label.starts_with("popup-"))
}

/// Instala a atualização pendente e reinicia; sem nenhuma, verifica de novo.
pub fn install(app: &AppHandle) {
    let pending = app.state::<Pending>();
    if pending.installing.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(update) = pending.update.lock().ok().and_then(|mut p| p.take()) else {
        pending.installing.store(false, Ordering::SeqCst);
        check(app, true);
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        let version = update.version.clone();
        // Reiniciar derrubaria a chamada: espera ela terminar.
        if in_call(&app) {
            notify(&app, "waitingCall", json!({ "version": version }), false);
            while in_call(&app) {
                std::thread::sleep(CALL_POLL);
            }
        }
        notify(&app, "progress", json!({ "version": version }), false);
        let mut received = 0u64;
        let mut shown = 0u64;
        let downloaded = tauri::async_runtime::block_on(update.download(
            |chunk, total| {
                received += chunk as u64;
                let percent = total
                    .filter(|t| *t > 0)
                    .map(|t| (received * 100 / t).min(100));
                if let Some(percent) = percent.filter(|p| *p > shown) {
                    shown = percent;
                    notify(
                        &app,
                        "progress",
                        json!({ "version": version, "percent": percent }),
                        false,
                    );
                }
            },
            || {},
        ));
        let result = downloaded.and_then(|bytes| {
            notify(&app, "installing", json!({ "version": version }), false);
            // O instalador fecha o app sem passar pelo fechamento normal.
            if let Err(error) = app.save_window_state(crate::saved_state()) {
                eprintln!("falha ao salvar o estado da janela: {error}");
            }
            // No Windows, abre o instalador e encerra o app; ele volta sozinho.
            update.install(bytes)
        });
        match result {
            Ok(()) => app.restart(),
            Err(error) => {
                eprintln!("falha ao instalar a atualização: {error}");
                app.state::<Pending>()
                    .installing
                    .store(false, Ordering::SeqCst);
                notify(&app, "installError", json!({ "version": version }), false);
                // Traz o botão "Atualizar agora" de volta, sem abrir o aviso.
                check_with(&app, false, false);
            }
        }
    });
}

/// Primeira verificação alguns segundos depois de abrir, sem atrasar o
/// início, e depois a cada 12 horas para quem deixa o app aberto direto.
pub fn check_later(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK_AFTER);
        loop {
            check(&app, false);
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumo_das_notas() {
        assert_eq!(summary(""), "");
        assert_eq!(
            summary("## Novidades\n\n- Várias contas\n- Sincronizar\n\nBaixe WhatsApp-Lite-Setup.exe abaixo."),
            "Novidades\nVárias contas\nSincronizar"
        );
        assert_eq!(summary("a\nb\nc\nd\ne\nf").lines().count(), NOTES_MAX_LINES);
        let long = summary(&"x".repeat(1000));
        assert_eq!(long.chars().count(), NOTES_MAX_CHARS);
        assert!(long.ends_with('…'));
    }
}
